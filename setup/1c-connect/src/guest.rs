//! Гостевая дверь: приём агентского клиента, допуск и разговор.
//!
//! **Дверь — ВТОРОЙ узел iroh со своим ключом и чужим ALPN** (замысел 7.12,
//! раздел «Гостевая дверь»). Своим ключом (`guest.key` рядом с `node.key`) —
//! затем, что ключ главного узла ездит по сети и лежит в кодах у партнёров, а
//! ключи агентских клиентов генерируются бесплатно: один узел на оба
//! протокола означал бы, что человека заливают заявками, и первое же
//! «Разрешить» не глядя отдаёт чужому ключу место настоящего клиента. Адрес
//! двери и есть секрет: не получил — не постучишься.
//!
//! Второй узел снимает три чужих вопроса разом: гостевое соединение не
//! попадает в общий реестр каналов (`channel::accept_all` кладёт туда всё и
//! вытесняет по ключу — партнёр того же ключа потерял бы канал), развилка по
//! ALPN в общем приёме не нужна, и дверь не живёт заодно с главным узлом.
//!
//! **Дверь стоит, только когда есть зачем** — открыт приём незнакомых или
//! есть разрешённый гость (`Door::needed`, и это ЕДИНСТВЕННОЕ место, где
//! вопрос решается). Иначе узла двери нет вовсе, и снаружи нет ничего.
//!
//! **Гость стороной соединения не становится.** Он получает ту базу, которая
//! открыта в коннекторе сейчас, под потолком этой машины, и уходит в тот же
//! сервер инструментов, что обслуживает местных агентов (`session::Serve`).
//! Карточки у него нет: он следует за текущей базой.
//!
//! Замысел целиком —
//! `docs/superpowers/specs/2026-12-07-agent-client-ticket-design.md`, разделы
//! «Гостевая дверь», «Допуск», «Разговор».

use crate::channel::{self, Channels};
use crate::enroll::short_key;
use crate::guests::Guests;
use crate::node::{self, Node, GUEST_ALPNS};
use crate::ops_host::McpServer;
use crate::peer::Falls;
use crate::peer_out::Out;
use crate::session::{Incoming, Open, Served, Serving};
use common::kit::Kit;
use common::Event;
use futures::channel::mpsc::UnboundedSender;
use iroh::endpoint::{Connection, VarInt};
use iroh::{EndpointAddr, EndpointId, SecretKey};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Файл ключа гостевой двери — СВОЙ, рядом с `node.key`.
///
/// Общий файл сделал бы ключ двери и ключ главного узла одной личностью на
/// проводе, а именно это и разводит два узла. Поле шифрования выводится из
/// имени файла (`node::field_for`), так что шифртекст одного не открывается
/// под именем другого.
pub const KEY_FILE: &str = "guest.key";

/// Как часто дверь переспрашивает, НАША ли открытая база.
///
/// Тот же такт, которым наблюдатель настроек перечитывает их файл
/// (`ops_host::watch_mcp`): живая ячейка параметров (`session::Live`) о смене
/// карточки никого не оповещает — её читают.
const BASE_WATCH: Duration = Duration::from_millis(200);

/// Сколько потоков вызовов гость держит одновременно.
///
/// **Ставится средствами QUIC**, настоящим вызовом
/// `Connection::set_max_concurrent_bi_streams` (`talk`), а не своим счётчиком:
/// второй предел поверх транспорта дал бы два разных мнения о том, когда
/// отказывать, — от этого продукт уже однажды отказался (`channel::accept_all`).
///
/// Восемь — то же число, каким спека ограничивает потоки ОБМЕНА (решение 8):
/// нового числа под тот же по сути вопрос («сколько потоков в одном
/// соединении многовато») не вводим. Гость — ОДИН агентский клиент: сегодня
/// его разговор идёт одним долгим потоком, переподключение даёт второй на
/// время, и восемь — запас, а не рабочая величина.
///
/// Что бывает на потолке: QUIC просто не даёт той стороне открыть девятый,
/// пока не закрылся какой-то из восьми, — он ждёт, а не отказывает. Своих
/// слов человеку тут поэтому нет и не нужно.
const GUEST_STREAMS: u32 = 8;

/// Код закрытия соединения на проводе — ноль, «закрыли нарочно».
///
/// Причина уже сказана словами рядом, и второй её экземпляр числом не
/// прочитает никто: разные числа здесь означали бы второе мнение об одном
/// событии (тот же довод, что у `channel::CLOSED_BY_US`).
const REFUSED: u32 = 0;

/// Живая гостевая дверь. Клонируется дёшево: приёму, разговорам и тому, кто
/// держит дверь снаружи, нужна одна и та же дверь.
#[derive(Clone)]
pub struct Door(Arc<Inner>);

struct Inner {
    /// Ключ двери — её личность на проводе, прочитанный один раз при подъёме.
    /// Держится здесь, чтобы повторный подъём (приём открыли, потом закрыли,
    /// потом открыли снова) не читал диск заново и не зависел от того, жив ли
    /// ещё доступ к хранилищу секретов.
    secret: SecretKey,
    guests: Arc<Guests>,
    serving: Serving,
    tx: UnboundedSender<Out>,
    /// Узел двери, пока она стоит. `None` — снаружи нет ничего.
    standing: Mutex<Option<Standing>>,
    /// До какого мига дверь принимает НЕЗНАКОМЫХ. `None` — приём закрыт.
    accepting: Mutex<Option<Instant>>,
    /// Замок на сам подъём — асинхронный, потому что подъём узла
    /// асинхронный, и держать через него обычный `Mutex` нельзя.
    ///
    /// Второй замок, а не один на всё: `address`, `live` и `lower` —
    /// СИНХРОННЫЕ (их зовёт окно с главного потока GPUI), и асинхронный замок
    /// им не достать. Без этого замка два одновременных `settle` поднимали бы
    /// два узла, и один из них оставался бы жить отвязанной задачей приёма.
    raising: tokio::sync::Mutex<()>,
}

/// Дверь стоит: её узел, её соединения и задача приёма.
struct Standing {
    node: Node,
    /// СВОЙ набор каналов двери — с партнёрским он не спорит (спорит только
    /// общий приём, которого у двери нет). По нему же отвечается «работает
    /// сейчас» (`Door::live`), и своего реестра живых гостей продукт не
    /// заводит.
    channels: Channels,
    accept: tokio::task::JoinHandle<()>,
    /// Рантайм, на котором дверь поднялась, — взятый при подъёме и принесённый
    /// СЮДА, в `Drop`.
    ///
    /// **Не `Handle::try_current()`, и это находка ревью задачи 3 (Important
    /// 1).** Гасят дверь `lower` и `settle`, а зовёт их окно с главного потока
    /// GPUI — рантайма там нет вовсе, `try_current` отказывает, и закрытие
    /// узла не звалось бы. Живые соединения гостей держат `Endpoint` за `Arc`,
    /// так что человек гасил дверь, а гость продолжал работать: ровно то
    /// третье состояние («живой, молчащий и бесполезный»), которое запрещено
    /// законом 5 спеки интерфейса. `Handle` клонируется и `spawn` с чужого
    /// потока умеет — поэтому берётся он один раз, в `raise`, где рантайм есть
    /// по построению (она `async`), а не угадывается на выходе.
    rt: tokio::runtime::Handle,
}

/// Дверь опустили — вместе с ней обязаны уйти и приём, и узел.
///
/// Приём — `abort`-ом (брошенная `JoinHandle` задачу ОТВЯЗЫВАЕТ, а не роняет:
/// тот же разряд находок, что у `peer::Falls`). Узел — задачей на том
/// рантайме, где дверь поднялась: вежливое закрытие асинхронно, а `Drop`
/// ждать не умеет (тот же приём, что у `channel::Control::drop`). Закрытие
/// узла рвёт и его соединения — поэтому гость, уже бывший на проводе,
/// узнаёт о погашенной двери, а не продолжает работать за ней.
impl Drop for Standing {
    fn drop(&mut self) {
        self.accept.abort();
        let node = self.node.clone();
        self.rt.spawn(async move { node.close().await });
    }
}

/// Почему гость не допущен — три случая, ровно по числу вопросов допуска.
///
/// Слова человеку лежат рядом с причиной, а не в другом конце файла, — тот же
/// приём, что у `peer::Denied`. Отдельным типом, а не ветвями внутри
/// `Denied`: там четыре вопроса про поток ВЫЗОВОВ к карточке, из которых
/// гость делит один, и втискивание двух разных вопросов в один `enum` — тот
/// же дефект, только зеркальный (замысел, раздел «Допуск»).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shut {
    /// Ключа нет в списке гостей.
    NotAllowed,
    /// Доступ к 1С на этой машине выключен.
    AccessOff,
    /// Открытая сейчас база стоит на другом компьютере.
    BaseElsewhere,
}

impl Shut {
    /// Что читает человек на той стороне. Без латиницы, без имени чужого
    /// продукта и без причины с провода: отказ — слова человеку, а не
    /// пересказ ошибки транспорта.
    pub fn words(self) -> &'static str {
        match self {
            Shut::NotAllowed => NOT_ALLOWED,
            Shut::AccessOff => ACCESS_OFF,
            Shut::BaseElsewhere => BASE_ELSEWHERE,
        }
    }

    /// Первая строка отказа — ею же он ложится в наш журнал. Вторых слов на
    /// одно решение не заводим: разошлись бы они на первой правке.
    fn line(self) -> &'static str {
        self.words().split('\n').next().unwrap_or("")
    }
}

/// Этого ключа в списке гостей нет. Человеку на той стороне — что делать, а
/// не «отказано»: дальше ход того, у кого стоит программа.
const NOT_ALLOWED: &str = "Этому устройству здесь подключаться не разрешали.\nПопросите того, у кого стоит программа, разрешить \
                           подключение и выдать код заново.";

/// Доступ к 1С выключен. По смыслу то же, что отвечают вызовам по каналу
/// (`peer`): предмет один, и называется он одним словом продукта
/// (`crate::SUBJECT`).
const ACCESS_OFF: &str = "Доступ к 1С на том компьютере выключен.\nПопросите включить его в окне программы.";

/// Открытая база стоит не здесь — решение владельца 7.12 «только владелец
/// базы пускает». Хозяин той базы разрешал ЭТОЙ машине, а не произвольному
/// устройству её владельца, и путать одно с другим нельзя.
const BASE_ELSEWHERE: &str = "Открытая сейчас база стоит на другом компьютере.\nПустить к ней может только тот, у кого она стоит, \
                              — попросите доступ у него.";

impl Door {
    /// Поднять дверь: прочитать её ключ и встать, если есть зачем.
    ///
    /// Ключ читается ЗДЕСЬ и отказ его — отказ подъёма двери, а не строка в
    /// журнал посреди работы (тот же порядок и тот же довод, что у
    /// `peer::start`). Дальше дверь решает сама, стоять ли ей: список гостей
    /// пуст и приём закрыт — узла не будет, и снаружи не будет ничего.
    ///
    /// `Result`, а не голая `Door`: не открывшийся ключ двери не должен
    /// кончать поток узла (партнёрская половина от двери не зависит), но и
    /// молчать о нём нельзя — тот, кто поднимает, говорит словами и живёт
    /// дальше без двери.
    pub async fn raise(kit: &Kit, guests: Arc<Guests>, serving: Serving, tx: UnboundedSender<Out>) -> Result<Door, String> {
        let secret = node::key_named(kit.state(), KEY_FILE)?;
        let door = Door(Arc::new(Inner {
            secret,
            guests,
            serving,
            tx,
            standing: Mutex::new(None),
            accepting: Mutex::new(None),
            raising: tokio::sync::Mutex::new(()),
        }));
        door.settle().await;
        Ok(door)
    }

    /// Переспросить себя: стоять или гаснуть.
    ///
    /// **Единственная дорога, которой дверь поднимается и гаснет.** Поводов
    /// у неё двое (приём и список гостей), и каждый меняется в своём месте —
    /// заявка открывает приём, человек разрешает или отзывает гостя. Если бы
    /// каждое из этих мест решало «стоит ли дверь» само, мнений о двери стало
    /// бы столько же, сколько мест. Поэтому места только СООБЩАЮТ о перемене
    /// зовом сюда, а решает один `needed`.
    pub async fn settle(&self) {
        let _raising = self.0.raising.lock().await;
        if !self.needed() {
            self.lower();
            return;
        }
        if self.standing_now() {
            return;
        }
        let alpns = GUEST_ALPNS.iter().map(|alpn| alpn.to_vec()).collect();
        let node = match Node::with_alpns(self.0.secret.clone(), alpns).await {
            Ok(node) => node,
            Err(e) => {
                self.say(Event::Fail(e));
                return;
            }
        };
        let channels = Channels::default();
        let accept = tokio::spawn(accepting(self.clone(), node.clone(), channels.clone()));
        // Рантайм берётся ЗДЕСЬ — там, где он есть по построению, а не на
        // выходе, где его может не быть (довод в поле `Standing::rt`).
        let rt = tokio::runtime::Handle::current();
        *self.lock_standing() = Some(Standing { node, channels, accept, rt });
    }

    /// Открыть приём незнакомых на названный срок — и встать, если ещё не
    /// стоим.
    ///
    /// Срок ДВЕРИ, а не ждущего: она перестаёт принимать незнакомых, а у
    /// того, кто уже постучался, свой срок решения (`enroll::DECISION`) и
    /// считается он тем же `Pending::left`. Двух сроков на одного человека не
    /// бывает.
    pub async fn open_for(&self, how_long: Duration) {
        *self.0.accepting.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + how_long);
        self.settle().await;
        // Срок вышел — дверь переспрашивает себя сама, иначе она стояла бы до
        // следующего чужого повода. Решение по-прежнему одно и то же
        // (`needed`): здесь только зов.
        let door = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(how_long).await;
            door.settle().await;
        });
    }

    /// Адрес двери — то, что уезжает в код для агента. `None` — дверь не
    /// стоит, и адреса у неё нет вовсе; это ответ, а не беда.
    pub fn address(&self) -> Option<EndpointAddr> {
        self.lock_standing().as_ref().map(|standing| standing.node.ticket_parts())
    }

    /// Кто сейчас на проводе — по живым соединениям двери
    /// (`Channel::is_open`), а не по своему реестру гостей: второй он был бы
    /// мерой того же, и расходился бы на каждой брошенной задаче.
    pub fn live(&self) -> Vec<EndpointId> {
        match self.lock_standing().as_ref() {
            Some(standing) => standing.channels.live_peers(),
            None => Vec::new(),
        }
    }

    /// Погасить дверь: узла больше нет, и снаружи нет ничего. Приём уходит
    /// вместе с ней (`Standing::drop`).
    pub fn lower(&self) {
        let _was = self.lock_standing().take();
    }

    /// Гостевой допуск: три вопроса и только они (замысел 7.12, раздел
    /// «Допуск»).
    ///
    /// 1. **Разрешён ли ключ** (`Guests::allowed`). Читает диск под замком, а
    ///    не снимок в памяти, — поэтому отзыв действует немедленно.
    /// 2. **Включён ли доступ к 1С** (`Serving::now`) — единственное, что
    ///    гость делит с партнёрским допуском. Пусто — это ответ, а не беда.
    /// 3. **НАША ли открытая база** (`Open::base_is_here`) — решение
    ///    владельца 7.12 «только владелец базы пускает».
    ///
    /// Ключ спрашивается ПЕРВЫМ нарочно: незнакомцу не за что знать, включён
    /// ли у нас доступ к 1С и чья база открыта, — иначе отказ стал бы
    /// способом разглядывать чужую машину.
    ///
    /// Третий вопрос задаётся на КАЖДОМ потоке, а не однажды при допуске
    /// соединения, и живое соединение сторожится отдельно
    /// (`until_base_leaves`): иначе гость уехал бы к чужой базе молча, сменой
    /// карточки у нас.
    ///
    /// Вопроса «стоит ли дверь» здесь нет: поток пришёл — значит стояла. Тот
    /// же приём, которым `Serving` отвечает на «включено ли», — второго
    /// места, где решается то же самое, не заводим.
    fn admit(&self, who: EndpointId) -> Result<Open, Shut> {
        if !self.0.guests.allowed(who) {
            return Err(Shut::NotAllowed);
        }
        let open = self.0.serving.now().ok_or(Shut::AccessOff)?;
        if !open.base_is_here() {
            return Err(Shut::BaseElsewhere);
        }
        Ok(open)
    }

    /// Есть ли зачем стоять. Один вопрос, один ответ — довод в `settle`.
    fn needed(&self) -> bool {
        self.accepting_now() || !self.0.guests.all().is_empty()
    }

    /// Открыт ли приём незнакомых прямо сейчас.
    ///
    /// Срок ЧИТАЕТСЯ, а не сторожится своим таймером: вышедший срок снимается
    /// тут же, на первом вопросе о нём. Таймер в `open_for` только будит
    /// `settle`, решения не принимает и разойтись с этим ответом ему нечем.
    fn accepting_now(&self) -> bool {
        let mut until = self.0.accepting.lock().unwrap_or_else(|e| e.into_inner());
        if until.is_some_and(|t| t <= Instant::now()) {
            *until = None;
        }
        until.is_some()
    }

    fn standing_now(&self) -> bool {
        self.lock_standing().is_some()
    }

    /// Отравленный замок не повод отказывать: данные берутся из паники —
    /// тот же приём и тот же довод, что у `channel::Channels::keep`.
    fn lock_standing(&self) -> std::sync::MutexGuard<'_, Option<Standing>> {
        self.0.standing.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Строка в журнал — своими словами (`common::Event`), как их говорит
    /// поток узла: перевод в готовую строку делает тот, кто слушает.
    fn say(&self, e: Event) {
        let _ = self.0.tx.unbounded_send(Out::Say(e));
    }

    /// Узел двери — только тестам, которым нужен звонок по петле (их
    /// `by_loopback`). Рабочий код спрашивает `address`.
    #[cfg(test)]
    fn node(&self) -> Node {
        self.lock_standing().as_ref().expect("дверь обязана стоять").node.clone()
    }
}

/// Приём звонков в дверь: соединение за соединением, пока она стоит.
///
/// Своего `channel::accept_all` здесь нет и быть не может: тот кладёт всё в
/// ОБЩИЙ реестр каналов и ведёт разговор НАШИМ протоколом (управляющий поток,
/// кадры `wire`). У гостя протокол чужой, и по его потокам идут сырые байты
/// json-rpc с первого и до последнего.
///
/// Возвращается, когда узел закрыт, — это конец работы, а не беда
/// (`Node::accept`).
async fn accepting(door: Door, node: Node, channels: Channels) {
    while let Some(incoming) = node.accept().await {
        let conn = match incoming {
            Ok(conn) => conn,
            // Сказать той стороне нечем — её конца у нас уже нет (тот же
            // довод, что у `channel::accept_all`).
            Err(why) => {
                door.say(Event::Warn(why));
                continue;
            }
        };
        tokio::spawn(talk(door.clone(), channels.clone(), conn));
    }
}

/// Один гость: допуск, предел потоков, потоки вызовов и сторож открытой базы.
///
/// **Предел одновременных потоков ставится средствами QUIC и настоящим
/// вызовом** — `Connection::set_max_concurrent_bi_streams` ниже. Своего
/// счётчика поверх транспорта нет: второй предел дал бы два разных мнения о
/// том, когда отказывать (довод целиком — в докстроке `channel::accept_all`).
/// До круга правок задачи 3 ссылка на этот вызов жила в докстроках, а в коде
/// предел был безымянным умолчанием quinn — расхождение докстроки с кодом
/// (Important 2 ревью).
///
/// Журнал — по одной строке на подключение, отключение и отказ. На вызов — ни
/// одной: их у агента сотни за сеанс, и журнал человека ими бы захлебнулся.
///
/// **Место четвёртому сторожу.** Отзыв разрешения будет рубить живого гостя
/// ТЕМ ЖЕ приёмом, что и уход базы (решение контроллера по Important 3): `who`
/// здесь на руках, и ветка `select!` ниже встанет рядом с `until_base_leaves`.
/// Через `Channels` до гостя тянуться не надо и нельзя: `keep` вытесняет по
/// ключу, и второе соединение того же ключа отняло бы у набора первое.
async fn talk(door: Door, channels: Channels, conn: Connection) {
    let who = conn.remote_id();
    let short = short_key(&who.to_string());
    if let Err(no) = door.admit(who) {
        shut(&conn, no);
        door.say(Event::Warn(format!("Агентский клиент {short} не допущен: {}", no.line())));
        return;
    }
    conn.set_max_concurrent_bi_streams(VarInt::from_u32(GUEST_STREAMS));
    let channel = channels.keep(conn.clone());
    door.say(Event::Say(format!("Агентский клиент {short} подключился")));
    // Поток за потоком, пока соединение живо: `answer` отказывает ровно
    // тогда, когда оно закрылось, и этого отказа ждать не надо — он и есть
    // конец присмотра. Своей задачей, а не веткой `select!`: сторож ниже
    // обязан успеть сказать причину СЛОВАМИ прежде, чем снятый `Hold`
    // последнего потока закроет соединение молча.
    let mut calls = {
        let (door, conn) = (door.clone(), conn.clone());
        Falls(tokio::spawn(async move {
            while let Ok(control) = channel.answer().await {
                tokio::spawn(one_call(door.clone(), conn.clone(), who, control));
            }
        }))
    };
    tokio::select! {
        _ = &mut calls.0 => {}
        () = until_base_leaves(&door.0.serving) => shut(&conn, Shut::BaseElsewhere),
    }
    door.say(Event::Say(format!("Агентский клиент {short} отключился")));
}

/// Один поток вызовов гостя — туда же, куда уходит местный агент.
///
/// Инструменты — только 1С: у гостя один код и один протокол, места под выбор
/// в чужом договоре нет (замысел, раздел «Разговор»).
///
/// Поток живёт не дольше сеанса (`until_stopped`, тем же, которым держатся
/// партнёрские) и не дольше самой задачи: `Falls` роняет мост с ребёнком под
/// ним, куда бы эта функция ни вышла, включая `abort` при погашенной двери.
/// Брошенная `JoinHandle` задачу ОТВЯЗЫВАЕТ, а не роняет, — весь разряд
/// находок проверки безопасности 11.11 вырос из этого.
async fn one_call(door: Door, conn: Connection, who: EndpointId, control: channel::Control) {
    let open = match door.admit(who) {
        Ok(open) => open,
        Err(no) => {
            shut(&conn, no);
            return;
        }
    };
    let (send, recv, hold) = channel::into_pipe(control);
    let mut task = Falls(open.serve().serve(Served::Mcp(McpServer::OneC), Incoming::Guest(tokio::io::join(recv, send))));
    tokio::select! {
        _ = &mut task.0 => {}
        () = open.until_stopped() => {}
    }
    drop(task);
    drop(hold);
}

/// Пока ОТКРЫТАЯ база стоит на этой машине. Возвращается ровно тогда, когда
/// текущая карточка увела её на другой компьютер.
///
/// **Опросом, а не подпиской, и потолок этого назван:** живая ячейка
/// параметров (`session::Live`) о смене карточки не оповещает никого — её
/// читают, и тем же тактом её читает наблюдатель настроек
/// (`ops_host::watch_mcp`). Значит разрыв замечается не мгновенно, а в
/// пределах такта. Снимется это тогда, когда у ячейки появится оповещение, —
/// своего такта поверх чужого продукт заводить не стал бы.
///
/// Выключенный доступ к 1С (`now()` пусто) здесь НЕ конец ожидания: его рубит
/// `Open::until_stopped` у каждого потока, и своих слов про доступ этот
/// сторож не говорит — иначе на один вопрос было бы два ответчика с разными
/// словами.
async fn until_base_leaves(serving: &Serving) {
    loop {
        if matches!(serving.now(), Some(open) if !open.base_is_here()) {
            return;
        }
        tokio::time::sleep(BASE_WATCH).await;
    }
}

/// Закрыть соединение гостя С ПРИЧИНОЙ словами.
///
/// Своих кадров у чужого протокола нет, и причина едет единственной дорогой,
/// какая у QUIC есть, — текстом закрытия. Молча оборванное соединение
/// агентский клиент показал бы человеку как «сервер отключился», то есть не
/// сказал бы ничего, — та же беда, которую чинили у вызовов по каналу
/// (`peer::pipe_calls`).
fn shut(conn: &Connection, why: Shut) {
    conn.close(VarInt::from_u32(REFUSED), why.words().as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfg::{Cfg, Ports};
    use crate::session::{Live, Serve};
    use iroh::endpoint::{ConnectionError, RecvStream, SendStream};
    use std::net::{Ipv4Addr, SocketAddr};
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// Предел ожидания в тесте: упавший шаг обязан выглядеть упавшим, а не
    /// зависшим прогоном (тот же приём и довод, что в `node.rs` и
    /// `channel.rs`).
    const WAIT: Duration = Duration::from_secs(20);

    /// Сколько ждём НЕсостоявшегося дозвона по чужому ALPN. Короче `WAIT`
    /// нарочно: здесь срок — не предел терпения, а само утверждение («за это
    /// время соединения не появилось»), и держать его двадцатью секундами
    /// значило бы платить ими за каждый прогон.
    const MISMATCH: Duration = Duration::from_secs(3);

    /// Свой каталог состояния на каждый тест: ключ двери и список гостей —
    /// файлы, и отбирать их друг у друга тесты не должны.
    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("onec-guest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Адрес узла для звонка ВНУТРИ процесса — петля и свой порт. Довод тот
    /// же, что у одноимённых помощников в `node.rs`, `channel.rs` и
    /// `enroll.rs`: iroh кладёт петлю в адрес узла только когда других
    /// интерфейсов нет вовсе, а на рабочей машине звонок пошёл бы на свой же
    /// адрес в локальной сети, то есть через брандмауэр, — и тест проверял бы
    /// настройки Windows, а не дверь.
    fn by_loopback(node: &Node) -> EndpointAddr {
        let port = node
            .endpoint()
            .bound_sockets()
            .into_iter()
            .find_map(|s| if s.is_ipv4() { Some(s.port()) } else { None })
            .expect("узел обязан был занять порт IPv4");
        EndpointAddr::new(node.id()).with_ip_addr(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port))
    }

    /// Параметры, у которых база КАЖДОЙ карточки стоит здесь: третий вопрос
    /// допуска отвечает «да».
    fn here(names: &[&str]) -> Cfg {
        let mut c = crate::cfg::cfg_with(names);
        for conn in c.connections.iter_mut() {
            conn.base_here = true;
        }
        c
    }

    /// Параметры, у которых база стоит НА ТОМ компьютере: третий вопрос
    /// допуска отвечает «нет».
    ///
    /// `base_here` снимается РУКОЙ, и сторож ниже — не украшение: умолчание
    /// `Connection::default()` здесь `true` (рукописный `impl Default`, довод
    /// в `cfg.rs`), так что «ничего не ставить» дало бы базу ЗДЕСЬ и тест не
    /// сторожил бы ничего. Ровно на этом он и упал в первом прогоне круга
    /// правок.
    fn elsewhere(names: &[&str]) -> Cfg {
        let mut c = crate::cfg::cfg_with(names);
        for conn in c.connections.iter_mut() {
            conn.base_here = false;
        }
        assert!(!c.current().base_is_here(), "образец обязан держать базу не здесь, иначе тест ничего не сторожит");
        c
    }

    /// Агентский клиент: свой узел iroh, который только звонит.
    async fn caller() -> Node {
        Node::with(iroh::SecretKey::generate()).await.unwrap()
    }

    /// Поднятая дверь со своим каталогом состояния, списком гостей и
    /// обслуживанием.
    struct Stand {
        door: Door,
        guests: Arc<Guests>,
        serving: Serving,
        /// Ячейка параметров живого обслуживания — ею тест переключает
        /// текущую карточку, как это делает «Сохранить» в окне.
        /// `None` — доступ к 1С выключен, и обслуживания нет вовсе.
        live: Option<Live>,
        tx: UnboundedSender<Out>,
        dir: PathBuf,
        /// Журнал двери. Он же держатель: закрытый приёмник читался бы как
        /// «слушать журнал некому».
        out: futures::channel::mpsc::UnboundedReceiver<Out>,
        /// Держатель: ушедший `Sender` читался бы как «сеанс кончился».
        _stop: Option<tokio::sync::watch::Sender<bool>>,
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Stand {
        /// Строки журнала двери, накопленные до появления искомой — или до
        /// срока, если она так и не появилась.
        ///
        /// Опросом, а не разовым вычерпыванием: сказанное дверью и прочитанное
        /// гостем идут разными дорогами (журнал — в ручку, причина отказа — по
        /// проводу), и к мигу, когда гость увидел закрытие, строка могла ещё
        /// не лечь. Утверждать по вычерпанному сразу значило бы сторожить
        /// скорость, а не факт.
        async fn journal_until(&mut self, needle: &str) -> Vec<String> {
            let deadline = Instant::now() + WAIT;
            let mut seen: Vec<String> = Vec::new();
            loop {
                while let Ok(out) = self.out.try_recv() {
                    if let Out::Say(e) = out {
                        seen.push(format!("{e:?}"));
                    }
                }
                if seen.iter().any(|l| l.contains(needle)) || Instant::now() >= deadline {
                    return seen;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }

    /// Разрешаем названные ключи, затем поднимаем дверь — в этом порядке:
    /// дверь стоит, только когда есть зачем.
    async fn stand(name: &str, allow: &[EndpointId], cfg: Option<Cfg>) -> Stand {
        let dir = dir(name);
        let guests = Arc::new(Guests::open(&dir).unwrap());
        for key in allow {
            guests.allow(*key).unwrap();
        }
        let serving = Serving::default();
        let (live, stop) = match &cfg {
            Some(cfg) => {
                let live = Live::new(cfg.clone());
                let ports = Ports { mcp: 0, vrunner: 0, web: 0 };
                let serve = Serve::shared(live.clone(), cfg, &Kit::at(&dir), Arc::new(|_| {}), ports, Arc::new(AtomicBool::new(true)));
                let (stop, stop_rx) = tokio::sync::watch::channel(false);
                serving.put(Arc::new(serve), stop_rx);
                (Some(live), Some(stop))
            }
            None => (None, None),
        };
        let (tx, out) = futures::channel::mpsc::unbounded();
        let door = Door::raise(&Kit::at(&dir), guests.clone(), serving.clone(), tx.clone()).await.unwrap();
        Stand { door, guests, serving, live, tx, dir, out, _stop: stop }
    }

    /// Звонок гостя в дверь названным ALPN.
    async fn dial(who: &Node, door: &Door, alpn: &[u8]) -> Connection {
        let to = by_loopback(&door.node());
        tokio::time::timeout(WAIT, who.endpoint().connect(to, alpn)).await.expect("дозвон не уложился в срок").unwrap()
    }

    /// Открыть поток вызовов, как его открывает агентский клиент.
    async fn opened(conn: &Connection) -> (SendStream, BufReader<RecvStream>) {
        let (send, recv) = conn.open_bi().await.unwrap();
        (send, BufReader::new(recv))
    }

    /// Один вызов по уже открытому потоку: спросить `initialize` и прочесть
    /// строку ответа разобранной.
    async fn one(send: &mut SendStream, recv: &mut BufReader<RecvStream>, id: u32) -> serde_json::Value {
        send.write_all(format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"initialize\"}}\n").as_bytes()).await.unwrap();
        let mut line = String::new();
        tokio::time::timeout(WAIT, recv.read_line(&mut line)).await.expect("инструменты обязаны ответить").unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("ответ обязан быть json-rpc ({e}): {line}"))
    }

    /// Один вызов в своём потоке — обычный путь агентского клиента.
    async fn ask(conn: &Connection, id: u32) -> serde_json::Value {
        let (mut send, mut recv) = opened(conn).await;
        one(&mut send, &mut recv, id).await
    }

    /// Слова, которыми дверь закрыла соединение. Своих кадров у чужого
    /// протокола нет, и причина едет единственной дорогой, какая у QUIC
    /// есть, — текстом закрытия.
    async fn refusal(conn: &Connection) -> String {
        match tokio::time::timeout(WAIT, conn.closed()).await.expect("дверь обязана закрыть соединение словами, а не молчать")
        {
            ConnectionError::ApplicationClosed(closed) => String::from_utf8_lossy(closed.reason.as_ref()).to_string(),
            other => panic!("отказ обязан быть словами, а не обрывом: {other:?}"),
        }
    }

    /// Человеческие ли это слова: латиницы в них нет вовсе (общее требование
    /// работы — ни имени чужого продукта, ни причины с провода).
    fn human(words: &str) -> bool {
        !words.is_empty() && !words.chars().any(|c| c.is_ascii_alphabetic())
    }

    /// Шаг 1. Разрешённый гость доходит до инструментов 1С.
    #[tokio::test]
    async fn an_allowed_guest_reaches_the_tools() {
        let guest = caller().await;
        let s = stand("reaches", &[guest.id()], Some(here(&["Buh"]))).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;

        let reply = ask(&conn, 1).await;
        assert_eq!(reply["id"], 1, "ответ обязан нести тот же номер, каким спрашивали: {reply}");
        assert!(reply.get("result").is_some(), "и быть ответом инструментов, а не отказом: {reply}");
        assert_eq!(s.door.live(), vec![guest.id()], "гость на проводе — его и показывает дверь");
    }

    /// Шаг 2. Выключенный доступ к 1С — отказ словами, не тишина.
    #[tokio::test]
    async fn a_guest_is_refused_in_words_while_access_is_off() {
        let guest = caller().await;
        let s = stand("access-off", &[guest.id()], None).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;

        let why = refusal(&conn).await;
        assert!(why.contains("оступ"), "отказ обязан назвать, чего нет: {why}");
        assert!(human(&why), "человеку — человеческие слова, без латиницы: {why}");
    }

    /// Шаг 3. Мусор вместо ndjson рвёт одно соединение, дверь жива.
    #[tokio::test]
    async fn rubbish_from_a_guest_kills_only_its_own_stream() {
        let guest = caller().await;
        let s = stand("rubbish", &[guest.id()], Some(here(&["Buh"]))).await;

        // Второе имя ALPN живое ровно так же, как первое.
        let conn = dial(&guest, &s.door, GUEST_ALPNS[1]).await;
        let (mut send, _recv) = conn.open_bi().await.unwrap();
        send.write_all("это не json вовсе\n".as_bytes()).await.unwrap();
        conn.close(0u32.into(), b"");

        let again = dial(&guest, &s.door, GUEST_ALPNS[0]).await;
        let reply = ask(&again, 7).await;
        assert_eq!(reply["id"], 7, "второй звонок обслужен — дверь мусор одного гостя не роняет: {reply}");
    }

    /// Шаг 4. Второй поток того же ключа не рвёт первый.
    #[tokio::test]
    async fn a_second_stream_of_the_same_guest_does_not_break_the_first() {
        let guest = caller().await;
        let s = stand("two-streams", &[guest.id()], Some(here(&["Buh"]))).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;

        let (mut first_send, mut first_recv) = opened(&conn).await;
        assert_eq!(one(&mut first_send, &mut first_recv, 1).await["id"], 1);

        let (mut second_send, mut second_recv) = opened(&conn).await;
        assert_eq!(one(&mut second_send, &mut second_recv, 2).await["id"], 2, "второй поток обслужен сам");

        assert_eq!(one(&mut first_send, &mut first_recv, 3).await["id"], 3, "и первый жив: второй его не тронул");
        assert_eq!(s.door.live(), vec![guest.id()], "два потока — одно соединение, а не два гостя");
    }

    /// Шаг 5. Двери не путаются ключами.
    #[tokio::test]
    async fn the_two_doors_do_not_share_their_keys() {
        let guest = caller().await;
        let partner = caller().await;
        let s = stand("two-doors", &[guest.id()], Some(here(&["Buh"]))).await;

        // Зачисленный ПАРТНЁР на гостевую дверь не проходит: гостевой допуск
        // в книгу зачислений не смотрит, и его там нет.
        let conn = dial(&partner, &s.door, GUEST_ALPNS[0]).await;
        let why = refusal(&conn).await;
        assert!(human(&why), "и ему — человеческие слова: {why}");
        assert!(!s.guests.allowed(partner.id()), "партнёра в списке гостей нет");

        // Протоколы не общие ВОВСЕ: нашим ALPN в гостевую дверь не
        // постучаться, гостевым — в главный узел.
        //
        // Утверждается не быстрота отказа, а то, что дозвон НЕ СОСТОЯЛСЯ.
        // Своего срока на несовпавший ALPN транспорт iroh не обещает — он
        // пробует пути, — и требовать его значило бы сторожить чужое
        // обещание: красным тут становился бы медленный путь, а не общий
        // протокол. Утверждение от этого не слабеет: соединения нет ни в ту
        // сторону, ни в другую, и дверь не приняла ни одного.
        let door_addr = by_loopback(&s.door.node());
        let ours_into_the_door = tokio::time::timeout(MISMATCH, partner.endpoint().connect(door_addr, crate::node::ALPN)).await;
        assert!(
            matches!(ours_into_the_door, Err(_) | Ok(Err(_))),
            "дверь объявляет только гостевые ALPN, и развилки по протоколу в ней нет"
        );
        let main = Node::with(iroh::SecretKey::generate()).await.unwrap();
        let main_addr = by_loopback(&main);
        let guest_into_the_node = tokio::time::timeout(MISMATCH, guest.endpoint().connect(main_addr, GUEST_ALPNS[0])).await;
        assert!(matches!(guest_into_the_node, Err(_) | Ok(Err(_))), "главный узел гостевых ALPN не объявляет");
        assert!(s.door.live().is_empty(), "ни партнёра, ни чужого протокола дверь не приняла");

        // А СВЕРКИ ключей между дверями нет: разрешение гостю ничего не
        // говорит про книгу зачислений, и машина, где стоят и коннектор, и
        // агентский клиент, остаётся партнёром с тем же ключом.
        let both = caller().await;
        s.guests.allow(both.id()).unwrap();
        let book = crate::enrolled::Book::open(&s.dir).unwrap();
        let card = here(&["Buh"]).current().id();
        assert!(book.enrolled_to(&card, both.id()).unwrap().is_none(), "список гостей в книгу зачислений не пишет");
        let mine = dial(&both, &s.door, GUEST_ALPNS[0]).await;
        assert_eq!(ask(&mine, 5).await["id"], 5, "один ключ законен на обеих дверях");
    }

    /// Шаг 6. Гость следует за базой, которую коннектор держит открытой.
    #[tokio::test]
    async fn a_guest_follows_the_base_the_connector_has_open() {
        let guest = caller().await;
        let s = stand("follows", &[guest.id()], Some(here(&["Buh", "Zup"]))).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;
        let (mut send, mut recv) = opened(&conn).await;
        assert_eq!(one(&mut send, &mut recv, 1).await["id"], 1);

        // Текущая карточка переключается на ДРУГУЮ СВОЮ базу.
        let mut after = here(&["Buh", "Zup"]);
        after.switch_current("Zup").unwrap();
        s.live.as_ref().expect("обслуживание есть").set(after);

        assert!(conn.close_reason().is_none(), "своя база сменилась на свою — рубить нечего");
        assert_eq!(one(&mut send, &mut recv, 2).await["id"], 2, "следующий вызов обслужен — уже новой базой");
        assert_eq!(ask(&conn, 3).await["id"], 3, "и новый поток допускается тем же порядком");
    }

    /// Шаг 6. Решение владельца 7.12: «только владелец базы пускает».
    #[tokio::test]
    async fn a_guest_is_cut_when_the_open_base_becomes_someone_elses() {
        let guest = caller().await;
        let mut s = stand("cut", &[guest.id()], Some(here(&["Buh", "Away"]))).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;
        assert_eq!(ask(&conn, 1).await["id"], 1, "гость работает");

        // Этот путь — ВПУЩЕН и срублен следом, и журнал его называет
        // «подключился». Утверждение нужно соседу
        // (`a_guest_is_refused_at_the_first_call_...`): там та же строка
        // запрещена, и вдвоём они различают недопуск НА ВХОДЕ от впуска с
        // разрывом через такт. Слова отказа у обоих путей одни, журнал —
        // разный, и подделать это нечем.
        let lines = s.journal_until("подключился").await;
        assert!(lines.iter().any(|l| l.contains("подключился")), "впущенный гость обязан называться подключённым: {lines:?}");

        // Текущая карточка переключается на ту, где база НА ТОМ компьютере.
        let mut after = here(&["Buh", "Away"]);
        after.connections.iter_mut().find(|c| c.name == "Away").unwrap().base_here = false;
        after.switch_current("Away").unwrap();
        assert!(!after.current().base_is_here(), "карточка «Away» держит базу на том компьютере");
        s.live.as_ref().expect("обслуживание есть").set(after);

        let why = refusal(&conn).await;
        assert!(human(&why), "рубим словами, а не молча: {why}");
        assert!(why.contains("друг") || why.contains("не здесь"), "и говорим, что база не наша: {why}");

        let again = dial(&guest, &s.door, GUEST_ALPNS[0]).await;
        assert_eq!(refusal(&again).await, why, "новый звонок — тот же ответ: вопрос один");
    }

    /// Шаг 7. После перезапуска дверь встаёт сама, если гости есть.
    #[tokio::test]
    async fn the_door_rises_again_for_an_allowed_guest() {
        let guest = caller().await;
        let stranger = caller().await;
        let s = stand("again", &[guest.id()], Some(here(&["Buh"]))).await;
        let was = s.door.address().expect("гость разрешён — дверь стоит").id;

        s.door.lower();
        assert!(s.door.address().is_none(), "опущенной двери снаружи нет вовсе");

        // Перезапуск: тот же каталог состояния, новая дверь.
        let again = Door::raise(&Kit::at(&s.dir), s.guests.clone(), s.serving.clone(), s.tx.clone()).await.unwrap();
        assert_eq!(
            again.address().expect("гость есть — дверь встала сама").id,
            was,
            "ключ двери лежит в guest.key, и перезапуск его не меняет"
        );

        let conn = dial(&guest, &again, GUEST_ALPNS[0]).await;
        assert_eq!(ask(&conn, 1).await["id"], 1, "гость дозвонился без нового разрешения");

        // Приём при этом закрыт: незнакомый ключ не проходит.
        let no = dial(&stranger, &again, GUEST_ALPNS[0]).await;
        assert!(human(&refusal(&no).await), "незнакомому — отказ словами");
        again.lower();
    }

    /// Шаг 10. Дверь стоит, ТОЛЬКО когда есть зачем.
    ///
    /// Сторож заведён самопроверкой: восемь тестов брифа поднимают дверь на
    /// уже разрешённом госте, и ни один не спрашивает, что будет без него.
    /// А это и есть главное обещание замысла — «иначе узел двери не
    /// поднимается, и снаружи нет ничего»: подмена `needed` на «всегда стоять»
    /// проходила бы все восемь.
    #[tokio::test]
    async fn the_door_stands_only_while_there_is_a_reason() {
        let s = stand("reason", &[], Some(here(&["Buh"]))).await;
        assert!(s.door.address().is_none(), "гостей нет и приём закрыт — узла двери нет вовсе, и снаружи нет ничего");
        assert!(s.door.live().is_empty(), "и на проводе никого");

        // Открыли приём незнакомых — дверь встала.
        s.door.open_for(Duration::from_millis(300)).await;
        assert!(s.door.address().is_some(), "приём открыт — это повод стоять");

        // Срок приёма вышел — дверь гаснет сама. Опросом, а не проверкой на
        // месте: гасит её задача срока, и утверждение «не погасла за `WAIT`»
        // сильнее, чем «не погасла прямо сейчас».
        let down = tokio::time::timeout(WAIT, async {
            while s.door.address().is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(down.is_ok(), "кончившийся приём обязан погасить дверь: поводов стоять не осталось");

        // А разрешённый гость держит её стоящей и без всякого приёма.
        let guest = caller().await;
        s.guests.allow(guest.id()).unwrap();
        s.door.settle().await;
        assert!(s.door.address().is_some(), "разрешённый гость — повод стоять");
        assert_eq!(ask(&dial(&guest, &s.door, GUEST_ALPNS[0]).await, 1).await["id"], 1, "и дозваниваться по ней можно");
    }

    /// Круг правок, Important 1 ревью: дверь гасят с потока БЕЗ рантайма —
    /// именно так её гасит окно с главного потока GPUI.
    ///
    /// Прежде `Drop for Standing` спрашивал `Handle::try_current()`, и на том
    /// потоке он отказывал: узел не закрывался, живые соединения гостей
    /// держали его за `Arc`, и человек гасил дверь, а гость продолжал
    /// работать. Все девять прежних тестов этого не видели — они зовут
    /// `lower()` изнутри `#[tokio::test]`, то есть по единственному пути,
    /// который и работал.
    #[tokio::test]
    async fn a_door_lowered_from_a_thread_without_a_runtime_goes_dark_for_a_guest_already_on_the_wire() {
        let guest = caller().await;
        let s = stand("lower-off-thread", &[guest.id()], Some(here(&["Buh"]))).await;
        let was = by_loopback(&s.door.node());
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;
        assert_eq!(ask(&conn, 1).await["id"], 1, "гость работает");

        // Гасим с чужого потока, где рантайма нет вовсе.
        let door = s.door.clone();
        std::thread::spawn(move || door.lower()).join().unwrap();
        assert!(s.door.address().is_none(), "дверь опущена");

        // Узел закрыт, и гость об этом узнаёт: соединения больше нет.
        let gone = tokio::time::timeout(WAIT, conn.closed()).await;
        assert!(gone.is_ok(), "погашенная дверь обязана погаснуть и для того, кто уже на проводе");

        // И снаружи правда нет ничего: новый звонок не состоится.
        let no = tokio::time::timeout(MISMATCH, guest.endpoint().connect(was, GUEST_ALPNS[0])).await;
        assert!(matches!(no, Err(_) | Ok(Err(_))), "у погашенной двери стучаться некуда");
    }

    /// Круг правок, находка контроллера: третий вопрос допуска на ПЕРВОМ
    /// звонке.
    ///
    /// Подмена `if !open.base_is_here()` на `if false` оставляла все девять
    /// тестов зелёными: единственный, кто сторожил решение владельца «только
    /// владелец базы пускает», проверял ДРУГОЙ путь — уход базы из-под уже
    /// работающего гостя (`until_base_leaves`). Вход был не закреплён ничем.
    ///
    /// Сторожится это ЖУРНАЛОМ, а не словами отказа: при снятой проверке
    /// гость был бы впущен, а через такт его срубил бы сторож базы — теми же
    /// словами. Разница видна там, где её не подделать: допущенный печатает
    /// «подключился», недопущенный — «не допущен», и второго у первого не
    /// бывает.
    #[tokio::test]
    async fn a_guest_is_refused_at_the_first_call_when_the_open_base_is_not_ours() {
        let guest = caller().await;
        let mut s = stand("not-ours", &[guest.id()], Some(elsewhere(&["Away"]))).await;
        let conn = dial(&guest, &s.door, GUEST_ALPNS[0]).await;

        let why = refusal(&conn).await;
        assert!(human(&why), "рубим словами, а не молча: {why}");
        assert!(why.contains("друг"), "и говорим, что база не наша: {why}");

        let lines = s.journal_until("не допущен").await;
        assert!(lines.iter().any(|l| l.contains("не допущен")), "отказ обязан лечь в журнал одной строкой: {lines:?}");
        assert!(
            !lines.iter().any(|l| l.contains("подключился")),
            "гость к чужой базе не допускается НА ВХОДЕ, а не впускается и рубится следом: {lines:?}"
        );
        assert!(s.door.live().is_empty(), "и соединения дверь не приняла");
    }
}
