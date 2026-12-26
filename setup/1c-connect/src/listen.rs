//! Локальный транспорт: сервер сам слушает порты рабочего места на петле
//! (127.0.0.1) — агент стучится на петлю отсюда же. Дальше — тот же
//! `session::Serve`, что и у туннеля: один разбор «порт → мост» на оба
//! транспорта. Переподключаться здесь не от чего, поэтому ни повторов, ни
//! состояния `Retrying` в этом режиме не бывает.
//!
//! **Портов тут ТРИ, и третий не такой, как пара.** Пара (`mcp`/`vrunner`)
//! несёт поток MCP как есть: соединение держит сам агент, и за ним встаёт
//! мост. Третий (`agent`) отвечает HTTP — его слушает `http::serve_http`, и
//! приходит на него не агент, а агентский КЛИЕНТ, которому нужен адрес
//! (работа «Локальный доступ к 1С»). Поднимается он здесь же и тем же `stop`,
//! но отказ его бинда пару не роняет: номер третьего человек нигде не
//! задавал.

use crate::cfg::Ports;
use crate::holder;
use crate::session::Serve;
use common::Event;
use std::net::Shutdown;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Текст отказа бинда: при `AddrInUse` называет держателя порта, если его
/// видно (`holder::of_port`), и признаёт незнание, когда не видно.
///
/// «Занят ДРУГИМ процессом» мы не говорим (находка владельца 26.10): про
/// невидимого держателя мы не знаем ни того, что он чужой, ни того, что он
/// ещё жив — им мог быть и наш же прежний процесс, уже успевший закрыться.
/// Правило ветки: говорить ровно то, что знаем.
fn busy_port_text(port: u16, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::AddrInUse {
        match holder::of_port(port) {
            Some(who) => format!("порт {port} занят процессом {who}"),
            None => format!("порт {port} занят, кем — не видно"),
        }
    } else {
        format!("порт {port}: {e}")
    }
}

/// После скольких подряд ошибок `accept()` сеанс сдаётся вместо того, чтобы
/// крутиться впустую (кончились дескрипторы или ошибка не проходит сама).
///
/// `pub(crate)`: приём соединений в крейте ведут двое — пара портов моста
/// здесь и третий порт агентского клиента (`http::serve_http`), — а вопрос
/// «после скольких подряд отказов сдаваться» у них один. Своё число у второго
/// значило бы две меры на один вопрос.
pub(crate) const MAX_ACCEPT_ERRORS: u32 = 20;
/// Пауза между попытками `accept()` после ошибки — не даёт циклу сжечь ядро,
/// пока ошибка не ушла сама (например, кто-то другой освободил дескрипторы).
/// `pub(crate)` по тому же доводу, что у порога выше.
pub(crate) const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(200);

/// Что значит «занять петлю» — ОДИН ответ на весь крейт: оба адреса, которыми
/// к нам приходит `localhost`. Читают его трое, и взять его больше негде:
/// слушатель (`bind_loopback` ниже), проба занятости третьего порта
/// (`busy_for_agent_port`) и сборка адреса, который называют человеку
/// (`http::address` — ей достаётся первый адрес, тот самый обязательный).
/// Первый адрес обязателен, второй — по возможности; почему так, сказано у
/// `bind_loopback`.
///
/// Прежде второй ответ на этот вопрос стоял у подбора (`ports::listening`
/// мерила ОДИН `127.0.0.1`), и расхождение было вечным: сосед на `[::1]:7841`
/// при свободном IPv4 читался подбором как «свободно», подбор отдавал тот же
/// номер на каждом улаживании, `bind` падал, и номер не уезжал никогда.
pub(crate) const LOOPBACK: [std::net::IpAddr; 2] =
    [std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)];

/// Можно ли занять петлю на этом порту — та же мера, которой её занимает
/// `bind_loopback`, только пробой и без удержания: IPv4 обязателен (не вышло
/// по ЛЮБОЙ причине — занять не сможем), IPv6 — лишь `AddrInUse` (на машине
/// без него занимать нечего).
fn loopback_is_free(port: u16) -> bool {
    let [v4, v6] = LOOPBACK;
    if std::net::TcpListener::bind((v4, port)).is_err() {
        return false;
    }
    !matches!(std::net::TcpListener::bind((v6, port)), Err(e) if e.kind() == std::io::ErrorKind::AddrInUse)
}

/// Держит ли порт НАШ коннектор — тот самый, чей слушатель тут и стоит.
///
/// Личность — по образу процесса и по владельцу, а не по номеру: номер
/// Windows переиспользует (находка автоматической проверки безопасности,
/// `publication::refuse_unless_ours`), а владелец — главный барьер, потому
/// что на терминальном сервере держателем соседнего номера часто окажется
/// коннектор ДРУГОГО пользователя этой же машины, и для нас он такой же
/// посторонний, как чужая программа (тот же довод у `verify::mcp_ports_fact`).
///
/// «Наш» здесь — не «этот процесс»: улаживание порта зовут пять дорог, и одна
/// из них — подкоманда `mcp` в отдельном процессе той же учётки. Спроси она
/// «мой ли это pid», и живой слушатель коннектора прочитался бы чужим, а в
/// файл памяти легло бы число, которого не слушает никто.
///
/// `listener_pid`, а не `holder::of_port`: тот заводит `netstat` и `tasklist`
/// на каждый вызов (замер в дереве — около 85 мс на `tasklist`), а здесь
/// нужен не текст человеку, а один вопрос ядру. Зовётся он только тогда, когда
/// порт УЖЕ оказался занят, — на свободном номере не платим и за это.
fn held_by_our_connector(port: u16) -> bool {
    let Some(pid) = holder::listener_pid(port) else { return false };
    let (Ok(our_image), Some(our_owner)) = (std::env::current_exe(), holder::current_owner()) else { return false };
    holder::image_of_pid(pid).is_some_and(|image| holder::same_image(&our_image, &image))
        && holder::owner_of_pid(pid).is_some_and(|owner| holder::same_owner(&our_owner, &owner))
}

/// «Занято» для подбора третьего порта — занято КЕМ-ТО ДРУГИМ, одной пробой
/// на весь вопрос «держит ли этот порт наш слушатель».
///
/// Образец — проба подбора порта публикации (`publication::busy_for_choice`):
/// порт, который слушаем мы сами, для подбора СВОБОДЕН — это тот самый номер,
/// который мы и хотим, а не повод уезжать на соседний.
///
/// **Чем это лучше прежнего признака `connector_alive`** (находки 1 и 2 ревью
/// задачи 3). Тот отвечал на другой вопрос — «жив ли наш коннектор», — и при
/// `true` отдавал запомненный номер БЕЗ пробы вовсе. Но слушатель есть только
/// при включённом доступе к 1С, а коннектор жив и с выключенным: окно открыто,
/// доступ выключен, посторонняя программа заняла номер — подбор отдавал его
/// всё равно, `bind` падал, а человеку показали бы адрес и ключ к чужому
/// процессу (анти-цель спеки «показать адрес, который не работает»). Здесь
/// спрашивается ровно то, что нужно знать: занят ли номер, и если занят — нами
/// ли.
pub(crate) fn busy_for_agent_port(port: u16) -> bool {
    !loopback_is_free(port) && !held_by_our_connector(port)
}

/// Порт, на котором СТОИТ слушатель агентского клиента, — `None`, когда не
/// стоит ни на каком: доступ к 1С выключен, база на другом компьютере, ключи
/// не открылись или `bind` не удался.
///
/// **Затем, что показывать адрес без слушателя нельзя** (анти-цель спеки, и
/// находка 1 ревью задачи 3). Номер, выбранный подбором
/// (`Cfg::ports().agent`), — это «какой номер МЫ попробуем занять», и ответом
/// на «куда звать агентский клиент» он быть не может: между выбором и `bind`
/// номер может достаться соседу, и тогда прежний ответ стал бы ложью. Здесь
/// один писатель — сам `bind` (успех ставит номер, остановка снимает), и
/// карточка в окне физически не может назвать человеку адрес, которого не
/// слушают: она спрашивает только эту ячейку (`gui::panel::agents_now`).
#[derive(Clone, Default)]
pub struct AgentListener(Arc<std::sync::Mutex<Option<u16>>>);

impl AgentListener {
    /// Номер, который слушают прямо сейчас, — или `None`.
    pub fn port(&self) -> Option<u16> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Объявить номер на время жизни возвращённого сторожа — и снять его,
    /// когда тот уйдёт.
    ///
    /// **Сторожем, а не парой вызовов** (находка 1 повторного ревью задачи 3).
    /// Прежде номер снимался одной строкой в ветви остановки, и этого было
    /// мало: `run` уходит и отказом (двадцать подряд неудачных `accept` —
    /// кончились дескрипторы), а тогда снятие миновалось. Сеанс падал,
    /// карточка краснела, а номер мёртвого слушателя продолжал отдаваться —
    /// ровно та болезнь, от которой лечила сама находка 1 первого круга:
    /// человеку показали бы адрес и ключ к тому, чего нет.
    ///
    /// Со сторожем снятие не забывается ни на одной дороге: он уходит вместе
    /// с кадром `run`, чем бы тот ни кончился.
    fn announce(&self, port: u16) -> Announced<'_> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
        Announced(self)
    }
}

/// Пока он жив — номер объявлен; ушёл — снят. Единственный писатель ячейки
/// `AgentListener` (докстрока `AgentListener::announce`).
pub struct Announced<'a>(&'a AgentListener);

impl Drop for Announced<'_> {
    fn drop(&mut self) {
        *self.0 .0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Занять порт на петле ОБОИМИ семействами адресов.
///
/// Зачем не один `127.0.0.1`: пока мы занимали только IPv4, `::1` оставался
/// свободен — и тот же логический порт спокойно забирал кто-то другой. На
/// стенде 26.10 это был проброс SSH с машины человека: `sshd` сдаётся только
/// если не смог НИ ОДНО семейство, занял `::1`, доложил «проброс поднят», и
/// готовый текст «рабочее место занято» (`tunnel::workstation_busy_text`) не
/// сработал ни разу. К какой базе попадёт агент, решал после этого порядок в
/// резолвере: `localhost` — это и `127.0.0.1`, и `::1`.
///
/// IPv4 обязателен. IPv6 — по возможности: на машине без него `bind` отвечает
/// отказом, и это не беда, занимать нечего. Но `AddrInUse` на `::1` — это
/// ровно тот случай, ради которого всё и делается: порт занят кем-то ещё, и
/// молчать нельзя.
async fn bind_loopback(port: u16) -> anyhow::Result<(TcpListener, Option<TcpListener>)> {
    let [v4_addr, v6_addr] = LOOPBACK;
    let v4 = TcpListener::bind((v4_addr, port)).await.map_err(|e| anyhow::anyhow!(busy_port_text(port, &e)))?;
    let v6 = match TcpListener::bind((v6_addr, port)).await {
        Ok(l) => Some(l),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return Err(anyhow::anyhow!(busy_port_text(port, &e))),
        Err(_) => None,
    };
    Ok((v4, v6))
}

/// Та же петля обоими семействами, но одним списком — тому, кто раздаёт
/// принятое не парой `select!`, а перечислением (`http::serve_http`).
///
/// Своей меры «что значит петля» здесь нет: список собирается из
/// `bind_loopback` выше, а тот — из `LOOPBACK`, единственного в крейте ответа
/// на этот вопрос (его же читает проба занятости, `busy_for_agent_port`).
/// Второй ответ рядом значил бы, что третий порт однажды займёт одно
/// семейство, а пара — два, и логический порт слушателя достанется соседу
/// (ровно случай со стенда 26.10, см. докстроку `bind_loopback`).
pub(crate) async fn bind_loopback_all(port: u16) -> anyhow::Result<Vec<TcpListener>> {
    let (v4, v6) = bind_loopback(port).await?;
    Ok(std::iter::once(v4).chain(v6).collect())
}

/// `accept()` того слушателя, которого может и не быть: без IPv6 ветка
/// `select!` обязана просто никогда не срабатывать, а не падать.
async fn accept_maybe(l: &Option<TcpListener>) -> std::io::Result<(TcpStream, std::net::SocketAddr)> {
    match l {
        Some(l) => l.accept().await,
        None => std::future::pending().await,
    }
}

/// Поднимает слушатели mcp и vrunner на петле, раздаёт принятые соединения
/// `serve` и поднимает рядом третий, HTTP-слушатель агентского клиента
/// (`http::serve_http`). Ошибка второго бинда ПАРЫ закрывает первый слушатель
/// и возвращается `Err` с номером занятого порта; ошибка третьего — только
/// слово в журнал.
/// Останавливается по `stop`: закрыть `TcpListener` уже принятых соединений
/// не трогает, поэтому каждое принятое соединение закрывается напрямую —
/// `shutdown` общего сокета доходит до моста, что бы тот сейчас ни делал, и
/// расходится по обеим его копиям дескриптора.
/// Куда вести принятое соединение: в СВОЙ мост или трубой в канал, к той стороне, где база.
///
/// Решается один раз, на весь сеанс, по сочетанию соединения (`cfg::Combo`) — не по каждому соединению и не по порту. «Уйти в канал,
/// когда база здесь» и «поднять своего ребёнка, когда базы нет» этим становятся невыразимы, а не запрещены условием.
///
/// Канал зовётся ЗАМЫКАНИЕМ, а не ручкой потока узла: слушатель собирается и без окна (`cargo build` без фичи `gui`), а поток узла
/// живёт за ней. Кто умеет увести соединение в канал, тот и даёт сюда замыкание.
#[derive(Clone)]
pub enum Toward {
    /// База здесь: поднимаем своего ребёнка тем же мостом, что и всегда.
    Child,
    /// База на другом компьютере: соединение уходит трубой в канал.
    Channel(ToChannel),
}

impl Toward {
    /// Куда вести принятое соединение — ОДНИМ решением, по сочетанию.
    ///
    /// Конструктор стоит здесь, рядом с типом и с тем, кто его потребляет, а не у сеанса: прежде сеанс считал развилку своим
    /// трёхзначным `Transport` и тут же пересобирал её в этот двузначный `Toward`, схлопывая два своих варианта в один отказ.
    /// Два слова на одну развилку — та же беда, что «две меры на один вопрос», только в словаре: читающий обязан держать в
    /// голове оба перечисления и помнить, какой вариант одного во что превращается у другого.
    ///
    /// **Ось одна — где база** (спека сочетаний). Третьим ходом здесь был ssh в среду разработки, и с 11.11 его нет: среда
    /// уехала из программы целиком (план `2026-11-11-env-removal.md`), а выбирать транспорт по режиму стало невыразимо.
    ///
    /// Отказа у этой развилки больше нет, и второго вопроса («а есть ли чем держать канал?») — тоже: ручка приходит сюда всегда,
    /// потому что узел (`peer::start`) поднимает и окно, и `connect`/`serve` (задача 4 плана «Сопряжение переезжает в бек»). До неё
    /// `serve` узла не поднимал, ручки не имел — и сторона без базы отказывала словами «связь держит окно программы». Отказ был
    /// правдой ровно пока окно было единственным местом, где живёт узел.
    pub fn of(combo: crate::cfg::Combo, to_channel: ToChannel) -> Toward {
        match Bridge::of(combo) {
            Bridge::Here => Toward::Child,
            Bridge::ThatSide => Toward::Channel(to_channel),
        }
    }
}

/// Где стоит мост к базе — ОДИН вопрос на оба пути, какими к мосту приходит агент: местный порт (`Toward::of` выше) и поток
/// подкоманды `1c-connect mcp` (`ops_host::run_mcp`).
///
/// **Заведён починкой 25.11, и вот чем.** Вопрос спрашивал только порт. Поток не спрашивал его вовсе — поднимал своего ребёнка
/// всегда, — и на карточке «база на той стороне» ребёнок не запускался (публикации тут нет, базы тут нет), а мост отвечал агенту
/// ПУСТЫМ списком инструментов. Живой агент `pi` читал `1c: connected, 0 tools` при здоровой базовой стороне, отдающей девять
/// (замер 25.11, раздел «Живой агент pi на местной модели» живого чек-листа): две дороги к одному ответу расходились, и расхождение
/// выглядело как «продукт ничего не умеет».
///
/// Своей меры здесь нет: ответ целиком берётся у сочетания (`Combo::base_is_here`), и спрашивается он словом, а не `bool` — иначе
/// у двух читателей опять оказалось бы два словаря.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bridge {
    /// База на этой машине: мост поднимает своего ребёнка здесь.
    Here,
    /// База на другом компьютере: мост стоит там, а здесь — только труба к нему.
    ThatSide,
}

impl Bridge {
    pub fn of(combo: crate::cfg::Combo) -> Bridge {
        if combo.base_is_here() {
            Bridge::Here
        } else {
            Bridge::ThatSide
        }
    }
}

/// Увести соединение в канал к той стороне, где база. Отказ — словами в журнал сеанса.
pub type ToChannel =
    std::sync::Arc<dyn Fn(crate::ops_host::McpServer, TcpStream) -> Result<tokio::sync::oneshot::Receiver<()>, String> + Send + Sync>;

/// `keys` — ключи карточек этого рабочего места: по ним слушатель агентского
/// клиента (`http::serve_http`) узнаёт пришедшего. Приходят они ПАРАМЕТРОМ, а
/// не открываются здесь: один `Keys` на процесс заводит тот, кто держит сеанс
/// (`agentkey::shared`), и строка, выданная окном, обязана узнаваться
/// слушателем — то есть память у них одна, а не две похожие.
///
/// Отказ открытия приезжает сюда `Err`, а не пустотой: «ключи не открылись» и
/// «дорога по адресу не нужна» — разные случаи, и у первого свои слова.
///
/// `waiting` — общий список заявок, ждущих ответа человека: в него слушатель
/// кладёт СТУК местного агентского клиента (`http::knock`). Один на окно,
/// командную строку и эту дорогу — довод целиком у `session::Wiring::waiting`.
///
/// `agent` — ячейка, в которую уезжает номер, ЗАНЯТЫЙ слушателем агентского
/// клиента (`AgentListener`): её и читает тот, кто показывает человеку адрес
/// (`gui::panel::agents_now` через `Session::agent_port`).
/// Пустая она во всех случаях, когда слушателя нет, — включая неудавшийся
/// `bind`, о котором прежде говорилось только строкой в журнале.
// Восемь — состояние ОДНОГО поднятого сеанса, и группировать их в структуру
// ради одного вызова значило бы заводить тип без собственного смысла (тот же
// довод и тот же приём, что у `bridge::pipe_jsonrpc`). Восьмым стала очередь
// заявок: без неё стук местного клиента некуда класть.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    serve: Arc<Serve>,
    ports: Ports,
    toward: Toward,
    keys: Result<Arc<crate::agentkey::Keys>, String>,
    waiting: crate::enroll::Requests,
    agent: AgentListener,
    on_event: impl Fn(Event),
    mut stop: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let (mcp_listener, mcp6) = bind_loopback(ports.mcp).await?;
    let (vrunner_listener, vrunner6) = match bind_loopback(ports.vrunner).await {
        Ok(l) => l,
        Err(e) => {
            drop(mcp_listener);
            drop(mcp6);
            return Err(e);
        }
    };
    // `Ok` здесь — не про цвет строки, а про состояние: `session::State::next`
    // переводит связь в «поднято» именно по нему. Нейтральным в журнале его
    // делает `session`, одной развилкой на оба транспорта: цвет решает тот,
    // кто пишет в журнал, а не тот, кто поднимает канал. Попытка сменить цвет
    // ЗДЕСЬ стоила того, что связь переставала подниматься вовсе, а карточка
    // навсегда застревала на «Включаю…» (30.10).
    on_event(Event::Ok(format!("Доступ к 1С включён: порты {} и {}", ports.mcp, ports.vrunner)));
    // Третий порт — слушатель агентского клиента, пришедшего по АДРЕСУ, и
    // поднимается он вместе с сеансом: выключатель отпускает его тем же
    // `stop`, которым гасит пару («выключено значит выключено, а не кроме вот
    // этого», догма владельца 26.10).
    //
    // **Только там, где база здесь.** К чужой базе эта дорога не ведёт вовсе
    // (анти-цель спеки): при `Toward::Channel` мост стоит на той машине, и
    // порт, по которому никто не отвечает по делу, хуже отсутствующего.
    //
    // **Занятый третий порт НЕ роняет включение** (пункт 3 «на что смотреть
    // ревьюеру», проверка 9 спеки): номер его человек нигде не задавал, и
    // отказать ему текстом про незнакомое число значило бы отнять у него и
    // пару, которая встала. Поэтому здесь слово в журнал, а не `?`.
    //
    // **Слово это — `Say`, а не `Warn`, и вот почему.** `Warn` переводит сеанс
    // в `State::Retrying` (`session::State::next`), то есть говорит «сейчас
    // повторим» — а повторять в локальном режиме нечего и некому (заголовок
    // этого модуля). Беда ли занятый третий порт, отвечается ОДНИМ ответом:
    // «не беда» — и его же говорит отчёт поддержки (`verify::mcp_ports_fact`,
    // находка 3 ревью). Слышен отказ не строкой, а пустой `agent`: адреса без
    // слушателя человек не увидит вовсе.
    let agent_listener = match (&toward, keys) {
        (Toward::Child, Ok(keys)) => match bind_loopback_all(ports.agent).await {
            Ok(listeners) => {
                let (serve, stop, waiting) = (serve.clone(), stop.clone(), waiting.clone());
                // Номер объявляется ПОСЛЕ удавшегося `bind` и только им: до
                // этой строки его не знает никто, кроме подбора. Снимается он
                // сторожем, уходящим вместе с кадром этой функции, — чем бы
                // она ни кончилась (`AgentListener::announce`).
                let announced = agent.announce(ports.agent);
                let task = tokio::spawn(async move {
                    if let Err(why) = crate::http::serve_http(listeners, keys, serve, waiting, stop).await {
                        crate::debug::aside(|| format!("слушатель агента кончился: {why}"));
                    }
                });
                // Сторож едет в паре с задачей: они живут ровно одинаково, и
                // отдельной переменной, которую можно забыть снять, тут нет.
                Some((task, announced))
            }
            Err(e) => {
                on_event(Event::Say(format!("агентский клиент по адресу обслуживаться не будет: {e}")));
                None
            }
        },
        // Ключи не открылись — своя беда и свои слова: номер порта тут не при
        // чём, и называть его было бы ложным следом.
        (Toward::Child, Err(why)) => {
            on_event(Event::Say(format!("агентский клиент по адресу обслуживаться не будет: ключи карточек не открылись — {why}")));
            None
        }
        (Toward::Channel(_), _) => None,
    };
    // Пара (задача моста, дубликат дескриптора) на каждое живое соединение.
    // Задача снимается из списка сама, как только закончилась — иначе список
    // и число открытых дескрипторов растут без предела за долгий рабочий
    // день реконнектов.
    let mut open: Vec<(JoinHandle<()>, std::net::TcpStream)> = Vec::new();
    // Вторые дескрипторы тех соединений, что уехали трубой в канал: своей задачи у них здесь нет, а закрывать их на остановке надо.
    // Убираются они тем же приёмом, что и задачи своих мостов, и по тому же доводу: без уборки список и число открытых дескрипторов
    // растут без предела за долгий рабочий день реконнектов (вторая проверка безопасности 11.11).
    let mut piped: Vec<(tokio::sync::oneshot::Receiver<()>, std::net::TcpStream)> = Vec::new();
    let mut mcp_errors = 0u32;
    let mut vrunner_errors = 0u32;
    loop {
        tokio::select! {
            r = mcp_listener.accept() => {
                handle_accept(r, &serve, &toward, ports, ports.mcp, &on_event, &mut open, &mut piped, &mut mcp_errors).await?;
            }
            r = vrunner_listener.accept() => {
                handle_accept(r, &serve, &toward, ports, ports.vrunner, &on_event, &mut open, &mut piped, &mut vrunner_errors).await?;
            }
            r = accept_maybe(&mcp6) => {
                handle_accept(r, &serve, &toward, ports, ports.mcp, &on_event, &mut open, &mut piped, &mut mcp_errors).await?;
            }
            r = accept_maybe(&vrunner6) => {
                handle_accept(r, &serve, &toward, ports, ports.vrunner, &on_event, &mut open, &mut piped, &mut vrunner_errors).await?;
            }
            _ = stop.changed() => {
                if *stop.borrow() {
                    for (_, w) in &open {
                        let _ = w.shutdown(Shutdown::Both);
                    }
                    for (_, w) in &piped {
                        let _ = w.shutdown(Shutdown::Both);
                    }
                    // **Порт отпускает не этот `abort`.** Он снимает лишь
                    // обёртку `serve_http`, а слушатели живут в задачах,
                    // которые она народила (`http::serve_on`), и до них abort
                    // не доходит: порт отпускают они сами по тому же `stop`
                    // (`http.rs`, ветвь `stop.changed()`), а дотягивает это
                    // падение рантайма сеанса (`session.rs`, `drop(rt)`).
                    // Снятие здесь — только чтобы обёртка не ждала их зря
                    // после того, как `run` уже вернулся.
                    if let Some((task, _)) = &agent_listener {
                        task.abort();
                    }
                    return Ok(());
                }
            }
        }
    }
}

/// Один исход `accept()`: на успехе — подготовить соединение и добавить его
/// в список живых (предварительно вымести завершившиеся — это и есть
/// уборка), на ошибке — предупреждение в журнал, пауза и, если ошибка не
/// отпускает `MAX_ACCEPT_ERRORS` раз подряд, завершение сеанса вместо
/// бесконечного холостого цикла.
#[allow(clippy::too_many_arguments)]
async fn handle_accept(
    r: std::io::Result<(TcpStream, std::net::SocketAddr)>,
    serve: &Arc<Serve>,
    toward: &Toward,
    ports: Ports,
    port: u16,
    on_event: &impl Fn(Event),
    open: &mut Vec<(JoinHandle<()>, std::net::TcpStream)>,
    piped: &mut Vec<(tokio::sync::oneshot::Receiver<()>, std::net::TcpStream)>,
    errors: &mut u32,
) -> anyhow::Result<()> {
    match r {
        Ok((stream, _)) => {
            *errors = 0;
            open.retain(|(h, _)| !h.is_finished());
            // Труба кончилась — её конец `done` уронен, и `try_recv` отвечает `Closed`: держать второй дескриптор больше незачем.
            piped.retain_mut(|(ended, _)| !matches!(ended.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Closed)));
            // База на другом компьютере — соединение уходит трубой в канал, и своего ребёнка здесь не поднимают вовсе.
            if let Toward::Channel(to_channel) = toward {
                if let Some(crate::session::Served::Mcp(kind)) = crate::session::Served::of_port(port, ports) {
                    // Второй дескриптор остаётся ЗДЕСЬ — тем же приёмом и по тому же доводу, что у своих мостов (`accept_for`):
                    // труба уезжает в поток узла и нашей остановки не слышит, а человек, выключивший доступ к 1С, вправе ждать, что
                    // выключилось и то, что уже идёт (находка проверки безопасности 11.11).
                    match stream.into_std().and_then(|s| s.try_clone().map(|w| (s, w))) {
                        Ok((s, watcher)) => match TcpStream::from_std(s) {
                            Ok(stream) => match to_channel(kind, stream) {
                                Ok(ended) => piped.push((ended, watcher)),
                                Err(why) => on_event(Event::Warn(why)),
                            },
                            Err(e) => on_event(Event::Warn(e.to_string())),
                        },
                        Err(e) => on_event(Event::Warn(e.to_string())),
                    }
                    return Ok(());
                }
            }
            match accept_for(serve, port, stream) {
                Ok(Some(entry)) => open.push(entry),
                // ponytail: порт всегда совпадает с тем, что знает `Serve` —
                // оба берутся из одного `cfg.ports()` при сборке сеанса;
                // `None` здесь означало бы рассогласование конфигурации, а
                // не рабочий случай, поэтому не журналируется отдельно.
                Ok(None) => {}
                Err(e) => on_event(Event::Warn(format!("порт {port}: не удалось подготовить соединение для моста: {e}"))),
            }
            Ok(())
        }
        Err(e) => {
            *errors += 1;
            on_event(Event::Warn(format!("порт {port}: не удалось принять соединение: {e}")));
            if *errors >= MAX_ACCEPT_ERRORS {
                return Err(anyhow::anyhow!("порт {port}: приём соединений не восстанавливается подряд уже {MAX_ACCEPT_ERRORS} раз: {e}"));
            }
            tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
            Ok(())
        }
    }
}

/// Раздваивает дескриптор принятого соединения перед тем, как отдать поток
/// мосту: вторая копия остаётся здесь на случай `stop` и уже не зависит от
/// того, что мост с первой копией делает (держит в мосте, читает построчно,
/// уже уронил). `shutdown` на любой копии закрывает общий сокет целиком.
fn accept_for(serve: &Serve, port: u16, stream: TcpStream) -> std::io::Result<Option<(JoinHandle<()>, std::net::TcpStream)>> {
    let std_stream = stream.into_std()?;
    let watcher = std_stream.try_clone()?;
    let async_stream = TcpStream::from_std(std_stream)?;
    // Порт решает ЗДЕСЬ и только здесь: дальше идёт слово (`Served`).
    Ok(crate::session::Served::of_port(port, serve.ports())
        .map(|what| (serve.serve(what, crate::session::Incoming::Local(async_stream)), watcher)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge;
    use common::kit::Kit;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Куда вести соединение, выбирает ОДНА ось — где база, и у всех пяти сочетаний ответ назван здесь целиком.
    ///
    /// Этот тест и есть то, чего не было 11.11: сторона с базой в парах A и B уходила в ssh-ветку и сеанса не поднимала вовсе
    /// (замер в плане `2026-11-11-env-removal.md`, раздел 1). Таблица названа по сочетаниям, а не по режиму: режим на этот вопрос
    /// больше не отвечает.
    ///
    /// Переехал сюда 12.11 вместе с решением: прежде он сверял промежуточный `session::Transport`, то есть ПЕРВУЮ половину
    /// развилки, а то, во что сеанс пересобирал её дальше, не сверял никто. Теперь сверяется сам ответ.
    ///
    /// Отказа здесь больше нет ни у одного из пяти сочетаний (задача 4 плана «Сопряжение переезжает в бек»): ручка канала есть
    /// всегда, потому что узел поднимает и окно, и `connect`/`serve`. «Ручки нет» перестало быть выразимым — вместе с `Option` у
    /// второго параметра и с `Result` у ответа.
    #[test]
    fn where_a_connection_is_led_follows_the_one_axis_that_says_where_the_base_is() {
        use crate::cfg::Combo::*;
        let channel: ToChannel = std::sync::Arc::new(|_, _| Err("в тесте канал не зовут".to_string()));
        for combo in [Alone, AcceptBaseHere, DialBaseHere] {
            assert!(matches!(Toward::of(combo, channel.clone()), Toward::Child), "{combo:?}: база здесь — свой мост");
        }
        for combo in [AcceptBaseThere, DialBaseThere] {
            assert!(
                matches!(Toward::of(combo, channel.clone()), Toward::Channel(_)),
                "{combo:?}: база на другом компьютере — труба в канал"
            );
        }
    }

    /// Та же ось, но спрошенная словом (`Bridge`) — и это ТОТ ЖЕ вопрос, который задаёт поток подкоманды `mcp`
    /// (`ops_host::run_mcp`). Сторож стоит на расхождении двух дорог: до 25.11 порт спрашивал ось, а поток не спрашивал её вовсе
    /// и поднимал своего ребёнка даже там, где базы нет, — агент читал «0 инструментов» (замер живого `pi` 25.11). Таблица
    /// называет все пять сочетаний: новое шестое покраснеет здесь, а не у человека на второй машине.
    #[test]
    fn both_roads_to_the_bridge_ask_one_question_where_the_base_is() {
        use crate::cfg::Combo::*;
        let channel: ToChannel = std::sync::Arc::new(|_, _| Err("в тесте канал не зовут".to_string()));
        for combo in [Alone, AcceptBaseHere, DialBaseHere] {
            assert_eq!(Bridge::of(combo), Bridge::Here, "{combo:?}");
        }
        for combo in [AcceptBaseThere, DialBaseThere] {
            assert_eq!(Bridge::of(combo), Bridge::ThatSide, "{combo:?}");
        }
        // И обе дороги читают ответ одинаково: `Toward` собран из `Bridge`, а не из второй копии условия.
        for combo in [Alone, AcceptBaseHere, DialBaseHere, AcceptBaseThere, DialBaseThere] {
            let same = match Toward::of(combo, channel.clone()) {
                Toward::Child => Bridge::Here,
                Toward::Channel(_) => Bridge::ThatSide,
            };
            assert_eq!(same, Bridge::of(combo), "{combo:?}: порт и поток обязаны отвечать одно");
        }
    }

    /// Тройка портов на один сеанс — из единственного в крейте источника
    /// тестовых портов (`ports::test_port`).
    ///
    /// Прежде здесь стоял свой «зонд-и-отпустить»: `bind(:0)`, запомнить
    /// номер, отпустить — и дальше считать номер своим. Это был ВТОРОЙ ответ
    /// на тот же вопрос, и неверный: номер приходил из эфемерного диапазона,
    /// то есть ровно оттуда, откуда ядро раздаёт порты и под `bind(:0)`
    /// соседнего теста, и под исходящие соединения. Между «отпустили» и
    /// «заняли сами» порт успевал достаться соседу — и падал не тот, кто
    /// виноват (замеры 22-23.11: `a_busy_port_fails_the_whole_session…` и
    /// `a_port_held_on_ipv6_only…` краснели по очереди, а по отдельности
    /// проходили все).
    ///
    /// `Ports` — `Copy` (`cfg::Ports`), и тесты ниже собирают его дважды,
    /// `Serve` и `run()` по экземпляру, не из нужды, а по привычке письма;
    /// важно в этом одно — ЧИСЛА у двух экземпляров одни и те же. (Прежде на
    /// этом месте стояло «`Ports` не `Clone`» — неправда с тех пор, как тип
    /// стал `Copy`.)
    ///
    /// Третий порт — тот, на котором `run()` поднимает слушателя агентского
    /// клиента, — и число ему даётся из того же счётчика, ОДНО на `Serve` и
    /// `run()` одного теста: разойдись они, и читатель `Ports::agent` искал бы
    /// слушателя не там, где его подняли.
    fn test_ports() -> (u16, u16, u16) {
        (crate::ports::test_port(), crate::ports::test_port(), crate::ports::test_port())
    }

    /// `Kit` без настоящего комплекта: бинарей mcp-1c/vrunner в нём нет —
    /// ровно то, что нужно тесту, которому важен только факт, что соединение
    /// дошло до моста, а не живая 1С.
    fn fake_kit() -> (Kit, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("onec-listen-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (Kit::at(&dir), dir)
    }

    fn recording_sink() -> (common::Sink, Arc<Mutex<Vec<Event>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        (Arc::new(move |e: Event| seen2.lock().unwrap().push(e)), seen)
    }

    #[tokio::test]
    async fn both_listeners_come_up_and_a_connection_reaches_the_bridge() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let (bridge_log, bridge_seen) = recording_sink();
        let serve_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, bridge_log, serve_ports, Arc::new(AtomicBool::new(true))));
        let (stop_tx, stop_rx) = watch::channel(false);
        let (on_event, events) = recording_sink();
        let run_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let task = tokio::spawn(async move {
            run(
                serve,
                run_ports,
                Toward::Child,
                Ok(keys),
                crate::enroll::Requests::default(),
                AgentListener::default(),
                move |e| on_event(e),
                stop_rx,
            )
            .await
        });

        // Ждём, пока оба слушателя поднимутся, вместо фиксированной паузы.
        for _ in 0..50 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Ok(_))) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let said: Vec<Event> = events.lock().unwrap().clone();
        assert!(
            // Именно `Ok`: по нему `session::State::next` узнаёт, что связь
            // поднялась. Цвет строки в журнале решает `session`, не этот вызов.
            said.iter().any(|e| matches!(e, Event::Ok(s) if s.contains(&mcp_port.to_string()) && s.contains(&vrunner_port.to_string()) && !s.contains("туннель"))),
            "{said:?}"
        );

        // Соединение на порт mcp доходит до dispatch: процесса mcp-1c в
        // фиктивном комплекте нет, запуск падает — мост пишет об этом
        // ровно одну строку в свой журнал.
        let _conn = TcpStream::connect(("127.0.0.1", mcp_port)).await.unwrap();
        for _ in 0..50 {
            if !bridge_seen.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let warns: Vec<Event> = bridge_seen.lock().unwrap().clone();
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(matches!(&warns[0], Event::Warn(s) if s.contains("mcp-1c")), "{warns:?}");

        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Порт, занятый кем-то на `::1`, — занятый порт, даже если IPv4
    /// свободен. Пока мы брали одно семейство, проброс SSH с другой машины
    /// забирал второе, `sshd` докладывал успех, и человек не узнавал ничего:
    /// оба коннектора горели зелёным, а к какой базе попадёт агент, решал
    /// порядок в резолвере (находка владельца 26.10).
    ///
    /// На машине без IPv6 занимать нечего — там тест просто нечего проверять,
    /// и это НЕ отказ: `bind_loopback` в таком случае работает на одном IPv4.
    #[tokio::test]
    async fn a_port_held_on_ipv6_only_is_still_busy() {
        // Номер — из тестового диапазона, а не эфемерный: отпущенный ниже
        // эфемерный порт успевал достаться соседнему тесту, и обратный
        // захват («освободившийся порт берём сами») падал на пустом месте.
        let port = crate::ports::test_port();
        let Ok(held) = std::net::TcpListener::bind(("::1", port)) else { return };
        let e = bind_loopback(port).await.unwrap_err().to_string();
        assert!(e.contains(&port.to_string()) && e.contains("занят"), "{e}");
        drop(held);
        let (v4, v6) = bind_loopback(port).await.expect("освободившийся порт берём сами");
        assert_eq!(v4.local_addr().unwrap().port(), port);
        assert!(v6.is_some(), "второе семейство тоже наше");
    }

    /// **Проба подбора третьего порта мерит ОБА семейства петли** — находка 2
    /// ревью задачи 3, и расхождение было вечным: `ports::listening` мерила
    /// один `127.0.0.1`, поэтому сосед на `[::1]:7841` при свободном IPv4
    /// читался подбором как «свободно», подбор отдавал тот же номер на каждом
    /// улаживании, `bind` слушателя падал — и номер не уезжал НИКОГДА.
    ///
    /// Теперь проба и слушатель читают один список адресов (`LOOPBACK`), и
    /// расходиться им негде. Вторая строка теста называет прежнюю меру прямо:
    /// она и сегодня отвечает «свободен» — но подбору третьего порта её больше
    /// не задают.
    #[test]
    fn the_pick_probe_sees_a_port_held_on_ipv6_only() {
        let port = crate::ports::test_port();
        let Ok(held) = std::net::TcpListener::bind(("::1", port)) else { return };
        assert!(!loopback_is_free(port), "петлю целиком не занять: второе семейство держит сосед");
        assert_eq!(crate::ports::listening(port).ok(), Some(false), "одно-семейная проба тут и лжёт — её подбору больше не задают");
        drop(held);
        assert!(loopback_is_free(port), "сосед ушёл — петля свободна");
    }

    /// **Свой собственный слушатель для подбора СВОБОДЕН** (находка 1 ревью
    /// задачи 3, образец — `publication::busy_for_choice`): это тот самый
    /// номер, который мы и хотим, а не повод уезжать на соседний. Прежде этот
    /// случай закрывал признак `connector_alive`, отвечавший на другой вопрос
    /// («жив ли коннектор»), и при живом коннекторе с ВЫКЛЮЧЕННЫМ доступом
    /// подбор отдавал номер, который держит посторонний.
    ///
    /// Тестовый процесс здесь и есть «наш коннектор»: образ и владелец у
    /// держателя порта — его собственные, и проба обязана признать их своими.
    #[tokio::test]
    async fn our_own_loopback_listener_is_free_for_the_pick() {
        let port = crate::ports::test_port();
        assert!(!busy_for_agent_port(port), "свободный номер свободен");
        let listeners = bind_loopback_all(port).await.expect("тестовый номер свободен");
        assert!(!loopback_is_free(port), "петля занята");
        assert!(!busy_for_agent_port(port), "занята НАМИ — для подбора это свободно");
        drop(listeners);
    }

    /// **Объявленный номер снимается на ЛЮБОМ выходе, а не только на
    /// остановке** (находка 1 повторного ревью задачи 3).
    ///
    /// Прежде снятие стояло одной строкой в ветви `stop`, и `run`, ушедший
    /// отказом (двадцать подряд неудачных `accept` — кончились дескрипторы),
    /// его миновал: сеанс падал, карточка краснела, а `Session::agent_port()`
    /// продолжал отдавать номер мёртвого слушателя — и карточка показала бы
    /// человеку адрес и ключ к тому, чего нет.
    ///
    /// Сторож (`Announced`) делает забывчивость невозможной: он уходит вместе
    /// с кадром, чем бы тот ни кончился. Тест изображает именно выход —
    /// кадром, который кончается отказом.
    #[test]
    fn the_announced_port_is_taken_back_on_any_exit_not_only_on_stop() {
        let agent = AgentListener::default();
        assert_eq!(agent.port(), None, "до `bind` номера не знает никто");

        // Отдельная функция, а не замыкание на месте: кадр обязан быть
        // настоящим, иначе сторож ушёл бы не по выходу из него, а по концу
        // выражения, и тест проверял бы не то.
        fn ends_in_a_refusal(agent: &AgentListener) -> Result<(), ()> {
            let _announced = agent.announce(7841);
            assert_eq!(agent.port(), Some(7841), "пока сторож жив — номер объявлен");
            Err(())
        }
        let failed = ends_in_a_refusal(&agent);

        assert!(failed.is_err(), "кадр кончился отказом, а не остановкой");
        assert_eq!(agent.port(), None, "и номер снят всё равно — иначе показали бы адрес мёртвого слушателя");
    }

    /// Занятый ТРЕТИЙ порт не роняет включение доступа к 1С (пункт 3 «на что
    /// смотреть ревьюеру», проверка 9 спеки): пара поднимается, связь встаёт,
    /// а о слушателе агентского клиента говорится словом в журнал.
    ///
    /// Довод не теоретический: третий номер человек нигде не задавал, и
    /// уронить им ВСЁ включение значило бы отказать человеку текстом про
    /// порт, о котором он не знает.
    ///
    /// **И номер при этом НЕ объявляется** (находка 1 ревью задачи 3): прежде
    /// о неудавшемся биндe говорилась одна строка в журнале, а улаженный номер
    /// оставался на месте — окно показало бы человеку адрес и ключ к чужому
    /// процессу. Теперь ответ на «куда звать клиент» один, и даёт его только
    /// удавшийся `bind`.
    #[tokio::test]
    async fn a_busy_agent_port_does_not_break_turning_access_on() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), ports, Arc::new(AtomicBool::new(true))));
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let held = std::net::TcpListener::bind(("127.0.0.1", agent_port)).unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let (on_event, events) = recording_sink();

        let agent = AgentListener::default();
        let task = {
            let agent = agent.clone();
            tokio::spawn(async move {
                run(serve, ports, Toward::Child, Ok(keys), crate::enroll::Requests::default(), agent, move |e| on_event(e), stop_rx).await
            })
        };
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Ok(_))) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let said: Vec<Event> = events.lock().unwrap().clone();
        assert!(
            said.iter().any(|e| matches!(e, Event::Ok(s) if s.contains(&mcp_port.to_string()))),
            "пара поднялась, несмотря на занятый третий: {said:?}"
        );
        // Слово — `Say`, а не `Warn`: `Warn` увёл бы сеанс в `Retrying`, то
        // есть пообещал бы повтор, которого в этом режиме не бывает.
        assert!(
            said.iter().any(|e| matches!(e, Event::Say(s) if s.contains(&agent_port.to_string()))),
            "про третий порт сказано словом: {said:?}"
        );
        assert!(!said.iter().any(|e| matches!(e, Event::Warn(_))), "и это не беда, а сведение: {said:?}");
        assert_eq!(agent.port(), None, "номера, которого не слушают, не объявляют: окно не покажет мёртвый адрес");
        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Свободный третий порт — слушатель агентского клиента встаёт вместе с
    /// сеансом, а выключатель его отпускает: «выключено значит выключено, а не
    /// кроме вот этого» (догма владельца 26.10).
    #[tokio::test]
    async fn the_agent_listener_comes_up_with_the_session_and_goes_with_it() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), ports, Arc::new(AtomicBool::new(true))));
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let (stop_tx, stop_rx) = watch::channel(false);
        let (on_event, events) = recording_sink();

        let agent = AgentListener::default();
        let task = {
            let agent = agent.clone();
            tokio::spawn(async move {
                run(serve, ports, Toward::Child, Ok(keys), crate::enroll::Requests::default(), agent, move |e| on_event(e), stop_rx).await
            })
        };
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Ok(_))) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Порт занят НАМИ: занять его снова нельзя, пока сеанс жив.
        assert!(std::net::TcpListener::bind(("127.0.0.1", agent_port)).is_err(), "слушатель агента занял третий порт");
        // И объявлен ТОТ ЖЕ номер: адрес человеку берётся отсюда, а не из
        // улаженного числа (`AgentListener`).
        assert_eq!(agent.port(), Some(agent_port), "занятый номер объявлен");

        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());
        // Порт отпущен вместе с сеансом. Ждём терпеливо: задача приёма узнаёт
        // о выключателе своим тактом, а не нашим.
        let mut freed = false;
        for _ in 0..100 {
            if std::net::TcpListener::bind(("127.0.0.1", agent_port)).is_ok() {
                freed = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(freed, "выключатель отпустил третий порт");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// База на другом компьютере — слушателя агентского клиента здесь нет
    /// вовсе: к чужой базе эта дорога не ведёт (анти-цель спеки «Ключ у
    /// карточки, чья база не здесь»), а порт, на котором никто не отвечает по
    /// делу, хуже отсутствующего.
    #[tokio::test]
    async fn no_agent_listener_where_the_base_is_on_another_computer() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), ports, Arc::new(AtomicBool::new(true))));
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let (stop_tx, stop_rx) = watch::channel(false);
        let (on_event, events) = recording_sink();
        let channel: ToChannel = std::sync::Arc::new(|_, _| Err("в тесте канал не зовут".to_string()));

        let agent = AgentListener::default();
        let task = {
            let agent = agent.clone();
            tokio::spawn(async move {
                run(
                    serve,
                    ports,
                    Toward::Channel(channel),
                    Ok(keys),
                    crate::enroll::Requests::default(),
                    agent,
                    move |e| on_event(e),
                    stop_rx,
                )
                .await
            })
        };
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Ok(_))) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(std::net::TcpListener::bind(("127.0.0.1", agent_port)).is_ok(), "третий порт никто не занял");
        assert_eq!(agent.port(), None, "и номера нет: к чужой базе эта дорога не ведёт, адрес показывать нечем");
        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Отключённый IPv6 — не отказ: занимать нечего, работаем на IPv4. Падать
    /// мы обязаны только на `AddrInUse`, то есть когда порт правда занят.
    #[tokio::test]
    async fn no_ipv6_on_the_machine_is_not_a_failure() {
        let port = crate::ports::test_port();
        let (v4, _v6) = bind_loopback(port).await.expect("IPv4 свободен — этого достаточно");
        assert_eq!(v4.local_addr().unwrap().port(), port);
    }

    #[tokio::test]
    async fn a_busy_port_fails_the_whole_session_and_frees_the_first_listener() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let serve_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), serve_ports, Arc::new(AtomicBool::new(true))));
        let busy = std::net::TcpListener::bind(("127.0.0.1", vrunner_port)).unwrap();
        let (_stop_tx, stop_rx) = watch::channel(false);

        let run_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let r = run(
            serve,
            run_ports,
            Toward::Child,
            Ok(keys),
            crate::enroll::Requests::default(),
            AgentListener::default(),
            |_: Event| {},
            stop_rx,
        )
        .await;
        let err = r.unwrap_err().to_string();
        assert!(err.contains(&vrunner_port.to_string()), "{err}");

        drop(busy);
        let retry = std::net::TcpListener::bind(("127.0.0.1", mcp_port));
        assert!(retry.is_ok(), "первый слушатель должен был освободиться");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Текст занятого порта говорит ровно то, что известно. Про невидимого
    /// держателя неизвестно ничего — ни что он чужой, ни что он ещё жив
    /// (находка владельца 26.10: «уже занят другим процессом» про давно
    /// свободный порт, который держал наш же прежний процесс).
    #[test]
    fn a_busy_port_claims_nothing_about_a_holder_it_cannot_see() {
        let in_use = std::io::Error::new(std::io::ErrorKind::AddrInUse, "address in use");

        // Держателя видно — это наш собственный слушатель, и он назван.
        let held = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let text = busy_port_text(port, &in_use);
        assert!(text.starts_with(&format!("порт {port} занят процессом ")) && text.contains("pid "), "{text}");
        drop(held);

        // Держателя не видно — ни слова о том, чей он и жив ли. Номер из
        // тестового диапазона (`ports::test_port`), а не отпущенный
        // эфемерный: отпущенный успевал достаться соседнему тесту, и
        // держатель внезапно становился виден — ровно та неустойчивость,
        // из-за которой падал не тот, кто виноват.
        let free = crate::ports::test_port();
        let text = busy_port_text(free, &in_use);
        assert_eq!(text, format!("порт {free} занят, кем — не видно"));
        assert!(!text.contains("другим процессом"), "{text}");

        // Не «занято» — причина как есть, без догадок о держателе.
        let text = busy_port_text(free, &std::io::Error::other("нет прав"));
        assert_eq!(text, format!("порт {free}: нет прав"));
    }

    #[tokio::test]
    async fn stop_closes_accepted_connections() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let serve_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), serve_ports, Arc::new(AtomicBool::new(true))));
        let (stop_tx, stop_rx) = watch::channel(false);
        let run_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let task = tokio::spawn(async move {
            run(
                serve,
                run_ports,
                Toward::Child,
                Ok(keys),
                crate::enroll::Requests::default(),
                AgentListener::default(),
                |_: Event| {},
                stop_rx,
            )
            .await
        });

        let mut client = loop {
            match TcpStream::connect(("127.0.0.1", mcp_port)).await {
                Ok(s) => break s,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        };

        // Живо: чтение не возвращает ничего за отведённое время (здесь мост
        // падает за миллисекунды — соединение живо только нашим дубликатом
        // дескриптора; случай с реально заблокированным мостом — тест ниже).
        let mut buf = [0u8; 1];
        let before = tokio::time::timeout(std::time::Duration::from_millis(150), client.read(&mut buf)).await;
        assert!(before.is_err(), "соединение не должно было закрыться само");

        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());

        // Закрыто: чтение теперь даёт 0 байт (EOF), а не висит и не падает.
        let after = tokio::time::timeout(std::time::Duration::from_secs(2), client.read(&mut buf)).await;
        assert_eq!(after.unwrap().unwrap(), 0, "после stop соединение должно быть закрыто");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 6B: комплект сломан (как у `fake_kit`) — ребёнка не поднять ни разу,
    /// но соединение не рвётся. Agent получает честный отказ на каждый
    /// запрос, а не тишину и не разрыв — иначе Zed счёл бы сервер упавшим и
    /// человеку пришлось бы руками поднимать оба порта заново.
    #[tokio::test]
    async fn a_broken_kit_answers_every_request_with_a_refusal_and_keeps_the_connection_open() {
        let cfg = crate::cfg::filled_for_test();
        let (mcp_port, vrunner_port, agent_port) = test_ports();
        let (kit, dir) = fake_kit();
        let serve_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let serve = Arc::new(Serve::new(&cfg, &kit, Arc::new(|_: Event| {}), serve_ports, Arc::new(AtomicBool::new(true))));
        let (stop_tx, stop_rx) = watch::channel(false);
        let run_ports = Ports { mcp: mcp_port, vrunner: vrunner_port, agent: agent_port };
        let keys = Arc::new(crate::agentkey::Keys::open(kit.state()).unwrap());
        let task = tokio::spawn(async move {
            run(
                serve,
                run_ports,
                Toward::Child,
                Ok(keys),
                crate::enroll::Requests::default(),
                AgentListener::default(),
                |_: Event| {},
                stop_rx,
            )
            .await
        });

        let mut client = loop {
            match TcpStream::connect(("127.0.0.1", vrunner_port)).await {
                Ok(s) => break s,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        };

        client.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await.unwrap();
        client.write_all(b"\n").await.unwrap();
        client.write_all(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        client.write_all(b"\n").await.unwrap();

        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        for _ in 0..100 {
            if got.iter().filter(|&&b| b == b'\n').count() >= 2 {
                break;
            }
            match tokio::time::timeout(std::time::Duration::from_millis(50), client.read(&mut buf)).await {
                Ok(Ok(0)) => panic!("соединение закрылось само, хотя ребёнка никто не трогал: {}", String::from_utf8_lossy(&got)),
                Ok(Ok(n)) => got.extend_from_slice(&buf[..n]),
                Ok(Err(e)) => panic!("{e}"),
                Err(_) => {}
            }
        }
        let text = String::from_utf8_lossy(&got).into_owned();
        let replies: Vec<serde_json::Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let init = replies.iter().find(|r| r["id"] == 1).unwrap_or_else(|| panic!("нет ответа на initialize: {text}"));
        assert!(init["result"]["protocolVersion"].is_string(), "{text}");
        let call = replies.iter().find(|r| r["id"] == 2).unwrap_or_else(|| panic!("нет ответа на tools/call: {text}"));
        assert_eq!(call["result"]["isError"], true, "{text}");
        assert!(call["result"]["content"][0]["text"].as_str().unwrap().contains("не запускается"), "{text}");

        // Живо: дальше читать — не EOF и не обрыв, несмотря на то что
        // ребёнок так и не поднялся.
        let still_open = tokio::time::timeout(std::time::Duration::from_millis(200), client.read(&mut buf)).await;
        assert!(still_open.is_err(), "соединение должно было остаться открытым: {text}");

        stop_tx.send(true).unwrap();
        assert!(task.await.unwrap().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Самовызывающийся фиктивный ребёнок (тот же приём, что у
    /// `bridge::tests::__echo_child`): читает построчно и не отвечает,
    /// EOF игнорирует — ровно то, что нужно следующему тесту, чтобы мост
    /// был реально заблокирован на чтении, а не просто не успел упасть.
    #[test]
    fn __lingering_child() {
        if std::env::var("LISTEN_LINGER").is_ok() {
            let mut s = String::new();
            while std::io::stdin().read_line(&mut s).map(|n| n > 0).unwrap_or(false) {}
            std::thread::sleep(std::time::Duration::from_secs(60));
            std::process::exit(0);
        }
    }

    #[tokio::test]
    async fn stop_closes_a_connection_whose_bridge_is_genuinely_blocked() {
        // В отличие от теста выше, ребёнок здесь по-настоящему запускается и
        // висит: `to_child` моста реально заблокирован на чтении у клиента,
        // как в жизни при молчащем агенте. Соединение закрывает именно наш
        // дубликат дескриптора — мосту тут помогать нечем.
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (log, _seen) = recording_sink();
        let rules = bridge::Rules::for_mcp(
            Arc::new(AtomicBool::new(true)),
            common::kit::Kit::at(std::env::temp_dir().join("onec-listen-rules-no-such-dir")),
            crate::access::Asking { who: crate::access::Asker::Known(crate::access::Identity::Me), agreed: crate::access::Ability::every() },
        );
        let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "listen::tests::__lingering_child", "--nocapture", "--quiet"]);
        cmd.env("LISTEN_LINGER", "1");

        // Исход потомка запоминаем: без этого провал запуска выглядел бы как
        // «соединение закрылось само» и причину пришлось бы искать руками.
        let (exit_tx, mut exit_rx) = tokio::sync::mpsc::unbounded_channel();
        let accept_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let std_stream = stream.into_std().unwrap();
            let watcher = std_stream.try_clone().unwrap();
            let async_stream = TcpStream::from_std(std_stream).unwrap();
            tokio::spawn(bridge::pipe_jsonrpc(async_stream, Ok(cmd), rules, log, move |code, _by_us, err| {
                let _ = exit_tx.send((code, err));
            }));
            watcher
        });

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let watcher = accept_task.await.unwrap();

        // Фиктивный потомок — это тестовый бинарь, и запускатель тестов печатает
        // в стандартный вывод свой баннер («running 1 test»). Мост честно
        // пересылает его клиенту, поэтому сначала вычитываем всё, что пришло
        // сразу, и только потом проверяем, что дальше тишина.
        let mut banner = [0u8; 256];
        while tokio::time::timeout(std::time::Duration::from_millis(200), client.read(&mut banner)).await.is_ok() {}

        let mut buf = [0u8; 1];
        // Ждём тишины, а не «за 300 мс не пришло ни байта»: под нагрузкой
        // (чужая сборка рядом, CI) потомок — а это целый тестовый бинарь —
        // успевает напечатать баннер уже после вычитывания выше, и прежняя
        // проверка падала на безобидных его байтах. Важно не молчание само
        // по себе, а то, что соединение не закрылось: закрытие — это `Ok(0)`,
        // всё остальное — тот же баннер, его просто пропускаем.
        loop {
            match tokio::time::timeout(std::time::Duration::from_millis(300), client.read(&mut buf)).await {
                Err(_) => break,
                Ok(Ok(0)) => panic!("мост реально заблокирован на чтении — соединение не должно было закрыться само"),
                Ok(Ok(_)) => continue,
                Ok(Err(e)) => panic!("чтение до shutdown не удалось: {e}"),
            }
        }
        if let Ok(Some((code, err))) = tokio::time::timeout(std::time::Duration::from_millis(1), exit_rx.recv()).await {
            panic!("фиктивный потомок не запустился (код {code}): {err}");
        }

        watcher.shutdown(Shutdown::Both).unwrap();
        let after = tokio::time::timeout(std::time::Duration::from_secs(5), client.read(&mut buf)).await;
        assert_eq!(after.unwrap().unwrap(), 0, "shutdown должен был закрыть соединение несмотря на заблокированный мост");
    }
}
