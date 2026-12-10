//! Слушатель агентского клиента: HTTP на третьем порту, а за ним — тот же
//! мост, что обслуживает местного агента по петле и гостя из двери.
//!
//! Замысел целиком — `docs/superpowers/specs/2026-12-09-local-access-design.md`,
//! часть 1. Коротко, зачем он вообще: клиент в вебвью дочернего процесса не
//! запускает, ему нужен АДРЕС, а на местном порту моста лежит не HTTP, а
//! поток MCP как есть.
//!
//! **Второго пути к базе здесь нет** (анти-цель спеки). Запрос уходит в тот
//! же `bridge::pipe_jsonrpc`, что обслуживает местного агента и гостя, —
//! значит выключатель, потолок записи, страж публикации и журнал действуют и
//! на этой дороге, и действуют они одной мерой, а не похожей.
//!
//! **Личность клиента — его ключ** (`agentkey::Keys`), и только он: ключ
//! приезжает на КАЖДОМ запросе (спека, 2.2), по нему же запрос находит своего
//! ребёнка. Сеанса MCP (`Mcp-Session-Id`) эта дорога не выдаёт вовсе, и это
//! решение, а не пропуск, — довод у `Children`.
//!
//! **Ритуал разрешения у этой дороги ЕСТЬ** — тот же, что на канале: стук,
//! экран одобрения, список разрешённых, «Отозвать разрешение» (решение
//! владельца 10.12, спека 2.5). Прежнее «кто знает ключ, тот и заходит» снято
//! его же словами. Приглашение в мост больше не ведёт: предъявивший его —
//! стучащийся (`Verdict::Knocking`), а в мост идёт только одобренный клиент.
//!
//! **Цена этой дороги, названная спекой вслух (2.1): скопированный ключ — это
//! РАЗДЕЛЁННОЕ удостоверение.** Унесли строку одобренного клиента в другую
//! программу — она войдёт как он, и различить их здесь нечем: предъявленное
//! узнаётся отпечатком строки, а строка у них одна. Человеку на экране это
//! выглядит как «одобрил одного, а вошли двое»: два клиента с одной строкой
//! дадут два стука, и одобрение первого молча впустит второго. Лечения в этой
//! работе нет (отпечаток процесса-стучащегося как сторож подмены предложен и
//! отклонён владельцем 10.12: «не усложняй»), и читателю кода это сказано
//! здесь нарочно — чтобы не считалось дефектом. На канале такого нет: там код
//! можно скопировать, а ключ узла нет.

use crate::agentkey::{Keys, Knock};
use crate::cfg::CardId;
use crate::enroll::{About, Decision, Pending, Request, Requests, Who};
use crate::ops_host::McpServer;
use crate::session::{Incoming, Serve, Served};
use http_body_util::BodyExt;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::time::Instant;

/// Единственный путь этой дороги. Иные — 404 без тела (спека, 1.1).
const PATH: &str = "/mcp";

/// Адрес, по которому агентский клиент зовут на эту машину, — ОДНА сборка на
/// весь продукт.
///
/// Собирается здесь, рядом с разбором запроса, а не в окне: путь, по которому
/// дорога отвечает, и путь, который мы называем человеку, — один вопрос, и
/// второй его ответчик разошёлся бы с первым молча. Окно берёт строку отсюда
/// (`gui::panel::local_access`).
///
/// Хозяин — обязательное семейство петли, и берётся оно РАЗБОРОМ
/// `listen::LOOPBACK`, а не вторым литералом `127.0.0.1`: измени там состав —
/// и здесь перестанет собираться, а не соврёт. Второй адрес того массива
/// (`::1`) человеку не называется: строка в поле одна, а занимаем мы оба
/// семейства затем, чтобы логический порт не достался соседу (докстрока
/// `bind_loopback`).
///
/// **Ответ «в сети» сюда ещё не приходил**: адрес сегмента — задача 5 плана
/// локального доступа; сегодня слушают только петлю, и называть что-то другое
/// значило бы дать человеку адрес, по которому никто не ответит.
///
/// `port` — номер, который слушатель ЗАНЯЛ (`session::Session::agent_port`),
/// а не улаженный номер подбора: иначе строка в поле обещала бы дорогу,
/// которой нет.
pub fn address(port: u16) -> String {
    let [host, _] = crate::listen::LOOPBACK;
    format!("http://{host}:{port}{PATH}")
}

/// Отказ на ключ — ОДИН текст на три случая: ключа нет вовсе, ключ не наш,
/// ключ не той карточки, что обслуживается сейчас.
///
/// **Одни слова на все три — решение спеки (2.4), а не экономия письма.**
/// Отказ не должен становиться способом перебирать чужие строки: различи их
/// словами, и предъявивший случайную строку узнал бы, какая из них «почти
/// подошла». Третий случай тут же: у человека с двумя карточками ключ
/// нетекущей — такой же «не тот», и говорить ему, какая карточка текущая,
/// незачем (поля адреса и ключа у нетекущей не показываются вовсе —
/// `gui::panel::local_access`).
pub const NO_KEY: &str =
    "Ключ для агента не подошёл. Скопируйте строку «Ключ для агента» из карточки в программе на этом компьютере и вставьте её в настройки своего клиента.";

/// Человек на этот стук ответил «не пускать».
///
/// **Свои слова, а не слова канала** (`enroll::DECLINED_TEXT` говорит «человек,
/// который выдал вам код» — а здесь ни кода, ни той стороны: человек и клиент
/// на одной машине, и предъявлен был ключ). Тот же довод, по которому сюда не
/// годятся и слова гостевой двери (спека, 2.4).
///
/// Совет ведёт к тому, что человек правда может сделать, и ни к чему больше:
/// ключ отказом не сгорает — приглашение живёт свои сутки, — поэтому повторный
/// запрос поднимет вопрос снова. Выдавать новый ключ незачем, и советовать это
/// значило бы послать человека чинить не ту беду.
pub const REFUSED_BY_PERSON: &str = "Подключение отклонено: в программе на этом компьютере на запрос разрешения ответили «не пускать». Если это недоразумение, ответьте «Разрешить» и повторите запрос.";

/// Человек не ответил на стук за срок (`enroll::DECISION`) — или закрыл вопрос,
/// не решив.
///
/// **Оба случая одними словами, и это не экономия.** Клиенту они
/// неразличимы — ответа не пришло, — и делать ему в них ровно одно: повторить
/// запрос, чтобы вопрос встал снова. Разные слова на одно действие были бы
/// обещанием разницы, которой нет.
///
/// Срока числом в словах нет нарочно: число живёт в одном месте
/// (`enroll::DECISION`), а переписанное сюда рукой разошлось бы с ним на первой
/// же правке.
pub const WAITED_TOO_LONG: &str = "Ответа на запрос разрешения не дождались. Повторите запрос: в программе на этом компьютере снова спросят, пускать ли этот клиент, — ответьте сразу.";

/// Наша беда, а не беда пришедшего: ключи карточек не прочитались (занятый
/// замок файла — это «не знаю», а не «нет», `Keys::knocking`).
pub const NOT_SURE: &str = "Сейчас не ответить: ключи карточек этого компьютера не прочитались. Повторите через минуту.";

/// Запрос дошёл, а ответа от 1С не дождались.
pub const NO_ANSWER: &str =
    "Ответа от 1С не дождались. Повторите запрос; если это повторяется, посмотрите журнал в программе на этом компьютере.";

/// Тело запроса — не одно сообщение JSON-RPC.
///
/// Связку сообщений одним телом эта дорога не принимает, и это не упущение:
/// связок нет в самом договоре MCP с редакции 2025-06-18, а мост читает
/// поток построчно — связка уехала бы ему одной строкой, которую он не
/// разберёт.
pub const NOT_ONE_MESSAGE: &str = "Запрос не понят: ожидается одно сообщение, а не связка и не пустое тело.";

/// Сколько ждём ответа от 1С на один запрос. Долго нарочно: выгрузка
/// конфигурации и тяжёлый запрос к базе идут минутами, а оборванный на
/// середине вызов человек прочитает как «инструменты не работают».
///
/// Срок истёк — ребёнок уходит целиком (`Children::forget`), а не остаётся с
/// неприбранным ответом в трубе: та строка была бы прочитана как ответ на
/// СЛЕДУЮЩИЙ запрос, то есть ответ уехал бы не тому.
const ANSWER_WAIT: Duration = Duration::from_secs(600);

/// Через сколько молчания ребёнок неиспользуемого ключа уходит сам. Срок
/// называет исполнитель (спека, «Что остаётся исполнителю»); полчаса — это
/// обеденный перерыв человека, после которого держать живой `mcp-1c` и сеанс
/// 1С под ним не за что.
///
/// **Больше `ANSWER_WAIT`, и это обязательно** (мелочь 4 ревью задачи 3,
/// сторожит тест `the_idle_deadline_outlives_the_wait_for_one_answer`). Стань
/// срок простоя короче срока одного ответа, и уборка вымела бы запись клиента,
/// пока по его трубе ИДЁТ разговор: следующий запрос поднял бы ВТОРОГО ребёнка
/// на тот же ключ, и два разговора пошли бы по двум трубам с одним
/// рукопожатием — ровно то, от чего ребёнок и заведён на клиента.
const IDLE: Duration = Duration::from_secs(30 * 60);

/// Как часто уборка обходит живые мосты сама, без запроса.
///
/// **Без своего такта правило `IDLE` не работало бы в своём же случае**
/// (находка 4 ревью задачи 3): уборка звалась только из `pipe_for`, то есть НА
/// ЗАПРОС, а случай её — ровно тот, когда запросов больше нет. Человек ушёл,
/// клиент закрыт — и `mcp-1c` с сеансом 1С под ним жили бы до выключения
/// доступа, держа единственную лицензию файловой базы
/// (`bridge::SESSION_LIMIT_TEXT`).
///
/// Минута — не выбор точности, а цена: обход стоит замок и один проход по
/// карте (мостов тут столько, сколько карточек), а опоздать он может ровно на
/// себя. Срок простоя от этого не становится «полчаса плюс минута» — он
/// становится «полчаса, замечено в пределах минуты».
const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// Что делать с запросом — решение целиком, без провода.
///
/// Отдельно от hyper затем, что проверяется оно и тестом без сети, и живым
/// клиентом, а решается в одном месте: иначе «пускать ли» отвечали бы разбор
/// пути и разбор ключа порознь.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    /// Иной путь — 404 без тела (спека, 1.1).
    NoSuchPath,
    /// Не `POST`: потока, который мы могли бы наполнять сами, у этой дороги
    /// нет вовсе, и `GET /mcp` обещать его не вправе (спека, 1.2).
    WrongWay,
    /// Отказ словами — с кодом, который этим словам подходит.
    Refused(u16, &'static str),
    /// Ключ наш, а клиент ещё не разрешён — это СТУК, а не отказ (спека, 2.5):
    /// в окне встаёт тот же вопрос, что по заявке канала, и запрос ждёт ответа
    /// человека.
    Knocking(CardId),
    /// В мост, и вот чья это карточка.
    ToBridge(CardId),
}

/// Ключ из запроса — заголовком или строкой запроса.
///
/// **Оба способа принимаются** (спека, 2.2): замерено по клиенту владельца —
/// он везёт `Authorization: Bearer`; строка запроса `?k=` остаётся тем
/// клиентам, у которых отдельного поля нет вовсе.
///
/// **Строка запроса раскодируется по правилам URL** (мелочь 2 ревью задачи 3).
/// Выданный ключ — base64url, и кодировать в нём нечего; но клиент, который
/// кодирует значения не глядя (`%41` вместо `A` — так делают многие), получал
/// бы «ключ не подошёл» и ни следа, почему. Раскодировать нечего — строка
/// остаётся собой, так что второго поведения это не заводит. `+` пробелом НЕ
/// считаем: в алфавите ключа его нет, а значит и обратного преобразования для
/// него быть не может.
///
/// Не-UTF-8 после раскодировки — не наш ключ (алфавит ключа весь в ASCII), и
/// дальше про него скажет `Keys::knocking` теми же словами, что про любой чужой.
pub(crate) fn key_of(auth: Option<&str>, query: Option<&str>) -> Option<String> {
    if let Some(bearer) = auth.and_then(|a| a.trim().strip_prefix("Bearer ")) {
        let bearer = bearer.trim();
        if !bearer.is_empty() {
            return Some(bearer.to_string());
        }
    }
    query?
        .split('&')
        .filter_map(|p| p.strip_prefix("k="))
        .filter_map(|v| percent_encoding::percent_decode_str(v).decode_utf8().ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

/// Разбор запроса в решение. Проверки — по порядку спеки (2.4), и каждый
/// отказ словами.
pub(crate) fn verdict(method: &str, path: &str, key: Option<&str>, keys: &Keys, serve: &Serve) -> Verdict {
    if path != PATH {
        return Verdict::NoSuchPath;
    }
    if method != "POST" {
        return Verdict::WrongWay;
    }
    let Some(key) = key else { return Verdict::Refused(401, NO_KEY) };
    // Кто пришёл — спрашивается ЕДИНСТВЕННОЙ мерой хранилища
    // (`Keys::knocking`): она же и решает, живо ли приглашение.
    //
    // Приглашение и одобренный клиент ведут в РАЗНОЕ (спека, 2.5): по
    // приглашению стучатся, в мост идёт только одобренный. Решает эту разницу
    // один вариант ответа хранилища, а не признак рядом с ним.
    let (card, knocking) = match keys.knocking(key, std::time::SystemTime::now()) {
        // Наша беда отделена от «ключ не наш» нарочно: занятый замок — это «не
        // знаю», и сворачивать его в отказ пришедшему значило бы лгать ему о
        // его же ключе (тот же довод, что у `Keys::knocking`).
        Err(_) => return Verdict::Refused(503, NOT_SURE),
        Ok(Knock::Unknown) => return Verdict::Refused(401, NO_KEY),
        Ok(Knock::Invited(card)) => (card, true),
        Ok(Knock::Approved(client)) => (client.card, false),
    };
    // Та ли это карточка, что обслуживается прямо сейчас, — спрашивается
    // ЕДИНСТВЕННОЙ мерой крейта (`Serve::is_for`, её же читает
    // `session::Open::is_for` у прочих дорог). Второй вопрос «а база-то
    // здесь?» здесь не нужен: когда базы здесь нет, сеанс уводит всё
    // трубой в канал и этого слушателя не поднимает вовсе.
    if !serve.is_for(&card) {
        return Verdict::Refused(401, NO_KEY);
    }
    if knocking {
        return Verdict::Knocking(card);
    }
    Verdict::ToBridge(card)
}

/// Как клиент себя назвал — `clientInfo.name` рукопожатия MCP, и это ЧУЖИЕ
/// слова: проверить их нечем, человеку они показываются в кавычках и вторыми,
/// после отпечатка (спека, 2.5).
///
/// Чистит их ТИП (`wire::SaysName`) — своей чистки здесь нет ни строки, и это
/// то же правило, по которому чищено самоназвание стороны канала: чужая строка
/// чистится один раз и до всего прочего.
///
/// Не прислал — пусто, и выдумывать нечем: строки самоназвания на экране тогда
/// нет вовсе (`enroll::maybe_says`). Тело не разобралось или это не
/// `initialize` — то же самое пусто: стук бывает на ЛЮБОМ запросе (разрешения у
/// клиента может не быть и к середине разговора), а имя говорят только в
/// рукопожатии.
fn says_name_of(body: &[u8]) -> crate::wire::SaysName {
    let said = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|msg| Some(msg.get("params")?.get("clientInfo")?.get("name")?.as_str()?.to_string()))
        .unwrap_or_default();
    crate::wire::SaysName::new(&said)
}

/// Стук: вопрос встаёт перед человеком, а запрос ждёт его ответа тот же срок,
/// что заявка канала (`enroll::DECISION`).
///
/// **Заявка кладётся в ТОТ ЖЕ список, что у канала** (`enroll::Requests`,
/// приходит сюда параметром — довод у `session::Wiring::waiting`): человек
/// видит один сценарий, и отвечают на эту заявку оба отвечающих — окно и
/// набранный `1c-connect allow`.
///
/// **Разрешение пишет не эта функция.** Она только спрашивает и ждёт; пишет его
/// применение ответа (`enroll::Taken::apply` → `agentkey::Keys::approve`), и
/// хранилище уезжает туда вместе с заявкой (`Pending::approving`). Напиши
/// удостоверение здесь — на набранную команду клиент получил бы «разрешено» без
/// записи на диске и после перезапуска постучался бы снова (шаг 11 плана,
/// находка 5 ревью задачи 2).
///
/// Ответ человека «разрешить» доезжает сюда уже ПОСЛЕ записи — порядок держит
/// `apply`, — поэтому вернувшемуся отсюда `Ok` в хранилище всегда есть что
/// найти.
async fn knock(
    keys: &Arc<Keys>,
    serve: &Arc<Serve>,
    waiting: &Requests,
    card: &CardId,
    print: &str,
    body: &[u8],
) -> Result<(), (u16, &'static str)> {
    let (answer, wait) = tokio::sync::oneshot::channel();
    let request = Request {
        who: Who::LocalKey(print.to_string()),
        about: About::LocalAgent { card: card.clone(), card_name: serve.current_card_name(), says_name: says_name_of(body) },
    };
    waiting.take(Pending::new(request, answer).approving(keys.clone()));
    match tokio::time::timeout(crate::enroll::DECISION, wait).await {
        Ok(Ok(Decision::Allow)) => Ok(()),
        Ok(Ok(Decision::Deny)) => Err((403, REFUSED_BY_PERSON)),
        // Закрыл вопрос, не решив; уборка сняла заявку; срок вышел — клиенту
        // это одно и то же: ответа не пришло (довод у `WAITED_TOO_LONG`).
        Ok(Ok(Decision::NoAnswer)) | Ok(Err(_)) | Err(_) => Err((403, WAITED_TOO_LONG)),
    }
}

/// Наша половина трубы к мосту: запрос пишется в неё, ответ читается из неё.
type Pipe = Arc<tokio::sync::Mutex<tokio::io::BufReader<tokio::io::DuplexStream>>>;

/// Живой мост одного одобренного клиента — один дочерний `mcp-1c` на клиента
/// (спека, 1.2 и 2.5).
struct Child {
    /// Чья это карточка. Нужна уборке: ребёнок карточки, которую перестали
    /// обслуживать, обязан уйти (`sweep`), иначе клиент продолжил бы работать с
    /// базой, которую уже отключили.
    card: CardId,
    pipe: Pipe,
    /// Когда по этому клиенту приходили последний раз — по нему ребёнок уходит
    /// за молчанием (`IDLE`).
    ///
    /// Время — `tokio::time::Instant`, а не `std`: в бою они одно и то же, а
    /// тест уборки иначе был бы невозможен — ждать полчаса настоящих он не
    /// может, а подменить ход часов умеет только часы рантайма.
    last: Instant,
}

/// Живые мосты этого слушателя — по одному на ОДОБРЕННОГО КЛИЕНТА.
///
/// **Ключ карты — отпечаток ключа клиента, а не карточка** (спека, 2.5; шаг 7
/// плана локального одобрения). Прежде это было одно и то же: ключ у карточки
/// был один. С шестой редакцией клиентов у карточки сколько угодно, и держать
/// их в одном ребёнке тесно — мост держит ОДНО рукопожатие на ребёнка и
/// помечает незавершённые вызовы номером JSON-RPC: у двух независимых клиентов
/// номера столкнутся, и ответ уедет не тому.
///
/// **«Какому ребёнку отдать запрос» отвечает ОДИН** — предъявленный ключ, и
/// отсюда же то, чего здесь нет: сеанса MCP (`Mcp-Session-Id`). Спека (2.5)
/// называет сеанс маршрутизацией, но ключ приезжает на КАЖДОМ запросе (2.2) и
/// отвечает на тот же вопрос — то есть второй ответчик на него был бы ровно
/// «две меры на один вопрос», главный разряд дефектов этого дерева. Договор MCP
/// сеанс не требует: сервер, не выдавший `Mcp-Session-Id` в ответе на
/// `initialize`, разговаривает без сеанса, и клиент обязан его не присылать.
/// Личность сеанс всё равно задать не может: клиент перезапустился — сеанс
/// новый, а разрешение то же (`a_restarted_client_keeps_its_permission`).
///
/// Строки ключа в памяти нет и здесь: отпечаток обратно в строку не собирается
/// никак.
///
/// Отозванного клиента (`agentkey::Keys::revoke`) уборка пока не метёт — это
/// задача 4 (шаг 5: «отзыв рвёт живого ребёнка»), и ключ карты заведён здесь
/// именно таким, чтобы ей было чем его назвать.
#[derive(Default)]
pub struct Children(Mutex<HashMap<String, Child>>);

impl Children {
    /// Труба к живому мосту ЭТОГО клиента: уже поднятая или только что
    /// поднятая. Второй ответ — поднимали ли её сейчас (тогда вызывающий
    /// отмечает подъём дороги, `Keys::child_started`).
    ///
    /// **Уборка здесь же, одним проходом, и поводов у неё два** — и оба те
    /// самые, что назвали «на что смотреть ревьюеру»:
    ///
    /// - человек сменил текущую карточку: ребёнок клиента прежней обязан уйти,
    ///   иначе тот продолжил бы работать с базой, которую уже отключили;
    /// - по клиенту долго не приходили: держать `mcp-1c` и сеанс 1С под ним не
    ///   за что.
    ///
    /// Уборка зовётся и на запрос (здесь), и своим тактом
    /// (`serve_on` → `SWEEP_EVERY`), но мера у неё ОДНА — `sweep` ниже. На
    /// запрос она затем, что смена текущей карточки обязана доходить до
    /// клиента немедленно, а тактом — затем, что случай срока простоя ровно
    /// тот, когда запросов больше нет вовсе (находка 4 ревью задачи 3).
    fn pipe_for(&self, card: &CardId, print: &str, serve: &Arc<Serve>) -> (Pipe, bool) {
        let mut all = self.sweep(serve);
        if let Some(ch) = all.get_mut(print) {
            ch.last = Instant::now();
            return (ch.pipe.clone(), false);
        }
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        // Своего способа поднимать ребёнка здесь нет: дорога одна и та же, что
        // у петли и у гостевой двери, — `Serve::serve`.
        drop(serve.serve(Served::Mcp(McpServer::OneC), Incoming::AgentClient(theirs)));
        let pipe: Pipe = Arc::new(tokio::sync::Mutex::new(tokio::io::BufReader::new(ours)));
        all.insert(print.to_string(), Child { card: card.clone(), pipe: pipe.clone(), last: Instant::now() });
        (pipe, true)
    }

    /// Вымести тех, кому жить больше не за что, и отдать карту дальше под тем
    /// же замком: кто её взял, тот и правит.
    ///
    /// **Поводов два, и оба те самые, что назвали «на что смотреть
    /// ревьюеру».** Мера на оба одна, и живёт она здесь — у двух её
    /// вызывающих (запрос и такт) своей копии правила нет.
    fn sweep(&self, serve: &Arc<Serve>) -> std::sync::MutexGuard<'_, HashMap<String, Child>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, ch| ch.last.elapsed() < IDLE && serve.is_for(&ch.card));
        all
    }

    /// Забыть мост этого клиента — труба роняется, мост видит конец потока и
    /// опускает ребёнка. Зовётся, когда разговор по трубе сорвался на
    /// середине: оставить её значило бы отдать недочитанный ответ следующему
    /// запросу (см. `ANSWER_WAIT`).
    fn forget(&self, print: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(print);
    }

    /// Сколько мостов живо — тестам, которым нужно увидеть ушедшего ребёнка.
    #[cfg(test)]
    fn live(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Посадить в карту СВОЮ трубу вместо живого моста и отдать её второй
    /// конец — тесту, который проходит дорогу целиком (провод, разбор, ключ,
    /// труба, ответ), а мост на том конце играет сам.
    ///
    /// Почему не живой мост: комплект тестового стенда поддельный, страж
    /// публикации отказывает ДО запуска ребёнка
    /// (`bridge::mcp_command_guarded`), и настоящего разговора по трубе в
    /// прогоне не бывает вовсе — то есть весь успешный путь `talk` не
    /// проверялся ни одним тестом (дыра, найденная ревью задачи 3). Тот же
    /// приём, которым `bridge` поднимает фиктивного ребёнка, только дешевле:
    /// процесс здесь не нужен — нужен собеседник.
    #[cfg(test)]
    fn plant(&self, card: &CardId, print: &str) -> tokio::io::DuplexStream {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let child =
            Child { card: card.clone(), pipe: Arc::new(tokio::sync::Mutex::new(tokio::io::BufReader::new(ours))), last: Instant::now() };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(print.to_string(), child);
        theirs
    }
}

/// Номер сообщения JSON-RPC, если он есть. Нет номера — это уведомление,
/// ответа на него не бывает вовсе.
fn id_of(msg: &serde_json::Value) -> Option<&serde_json::Value> {
    msg.get("id").filter(|v| !v.is_null())
}

/// Один разговор по трубе: запрос туда, ответ оттуда.
///
/// `Ok(None)` — уведомление: ответа не будет, и ждать его значило бы висеть до
/// `ANSWER_WAIT` на каждом `notifications/initialized`.
async fn talk(
    children: &Arc<Children>,
    keys: &Arc<Keys>,
    serve: &Arc<Serve>,
    card: &CardId,
    print: &str,
    body: &[u8],
) -> Result<Option<String>, (u16, &'static str)> {
    let Ok(msg) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Err((400, NOT_ONE_MESSAGE));
    };
    if !msg.is_object() {
        return Err((400, NOT_ONE_MESSAGE));
    }
    // Строка пересобирается компактной, а не везётся как пришла: мост читает
    // поток ПОСТРОЧНО, и красиво напечатанный клиентом JSON уехал бы ему
    // пятью строками, ни одна из которых не сообщение.
    let line = format!("{msg}\n");
    let want = id_of(&msg).cloned();
    let (pipe, raised) = children.pipe_for(card, print, serve);
    if raised {
        // Подъём ребёнка — в дневник КЛИЕНТА, и отметка названа тем, что она
        // есть (`Keys::child_started`): на каждый ЗАПРОС тут не пишется ничего
        // — читателя у той секунды нет ни одного. Отказывать человеку из-за
        // того, что отметка не легла, не за что: разговор от неё не зависит.
        let _ = keys.child_started(print);
    }
    // **Запросы ОДНОГО клиента идут по его трубе чередом, а не отказом.**
    // Правило «этим ключом уже работают» (`BUSY_KEY` и его 409) снято вместе с
    // «ребёнок на карточку» (шаг 9 плана): оно стерегло столкновение номеров
    // JSON-RPC у двух НЕЗАВИСИМЫХ клиентов, а теперь у каждого клиента свой
    // ребёнок, и столкнуться им нечем. Своих запросов у клиента может быть два
    // разом — и замок трубы выстраивает их в очередь: в ней ждут того же, чего
    // ждал бы отказ, только без потери запроса.
    //
    // Цена названа: пока по трубе идёт долгий вызов, второй запрос того же
    // клиента ждёт его до `ANSWER_WAIT`. Разводить их по двум трубам нельзя —
    // это второй ребёнок на одно удостоверение, то есть второе рукопожатие и
    // второй сеанс 1С.
    let mut guard = pipe.lock().await;
    if guard.write_all(line.as_bytes()).await.is_err() || guard.flush().await.is_err() {
        children.forget(print);
        return Err((503, NO_ANSWER));
    }
    let Some(want) = want else { return Ok(None) };
    loop {
        let mut got = String::new();
        let read = tokio::time::timeout(ANSWER_WAIT, guard.read_line(&mut got)).await;
        match read {
            Ok(Ok(n)) if n > 0 => {}
            // Конец потока, ошибка чтения или истёкший срок — всё это значит,
            // что разговор по этой трубе продолжать нельзя.
            _ => {
                drop(guard);
                children.forget(print);
                return Err((503, NO_ANSWER));
            }
        }
        let Ok(answer) = serde_json::from_str::<serde_json::Value>(&got) else { continue };
        // Чужие строки пропускаем: мост может прислать уведомление сервера, и
        // ждём мы ответ со СВОИМ номером, а не первый попавшийся.
        if id_of(&answer) == Some(&want) {
            return Ok(Some(got));
        }
    }
}

type Reply = hyper::Response<http_body_util::Full<hyper::body::Bytes>>;

/// Слова человеку телом ответа. `text/plain`, а не JSON-RPC: это говорится
/// ДО моста, то есть тому, кто ещё не разговор, а стук в дверь.
fn words(code: u16, text: &str) -> Reply {
    hyper::Response::builder()
        .status(code)
        .header(hyper::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(http_body_util::Full::new(hyper::body::Bytes::from(text.to_string())))
        .expect("ответ словами собирается из своих же литералов")
}

/// Ответ моста — телом или одним событием потока, по `Accept` клиента (спека,
/// 1.2).
///
/// ponytail: поток — ровно одно событие и конец. Своего потока, который мы
/// наполняли бы сами, у этой дороги нет (`GET /mcp` — 405), так что событий
/// на один запрос бывает ровно одно; настоящая многосерийность появится, когда
/// появится, чем её наполнять.
fn answer_body(json: String, sse: bool) -> Reply {
    let (kind, text) = if sse { ("text/event-stream", format!("data: {json}\n\n")) } else { ("application/json", json) };
    hyper::Response::builder()
        .status(200)
        .header(hyper::header::CONTENT_TYPE, kind)
        .body(http_body_util::Full::new(hyper::body::Bytes::from(text)))
        .expect("ответ моста собирается из своего же текста")
}

/// Один запрос целиком: разбор, решение, мост.
async fn answer(
    req: hyper::Request<hyper::body::Incoming>,
    keys: Arc<Keys>,
    serve: Arc<Serve>,
    waiting: Requests,
    children: Arc<Children>,
) -> Result<Reply, std::convert::Infallible> {
    let (parts, body) = req.into_parts();
    let auth = parts.headers.get(hyper::header::AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let sse =
        parts.headers.get(hyper::header::ACCEPT).and_then(|v| v.to_str().ok()).map(|a| a.contains("text/event-stream")).unwrap_or(false);
    let key = key_of(auth.as_deref(), parts.uri.query());
    let (card, knocking) = match verdict(parts.method.as_str(), parts.uri.path(), key.as_deref(), &keys, &serve) {
        // Тела у 404 нет (спека, 1.1): сказать нечего — такого пути у нас не
        // бывает, и объяснять чужому сканеру устройство программы незачем.
        Verdict::NoSuchPath => {
            return Ok(hyper::Response::builder().status(404).body(http_body_util::Full::default()).expect("пустой ответ"))
        }
        Verdict::WrongWay => {
            let mut r = words(405, "Этим способом сюда не обращаются: сообщения приходят телом запроса.");
            r.headers_mut().insert(hyper::header::ALLOW, hyper::header::HeaderValue::from_static("POST"));
            return Ok(r);
        }
        Verdict::Refused(code, text) => return Ok(words(code, text)),
        // Стук решается ниже: ему нужно тело запроса — оттуда берётся
        // самоназвание клиента, которое человек увидит на экране.
        Verdict::Knocking(card) => (card, true),
        Verdict::ToBridge(card) => (card, false),
    };
    // Отпечаток считается от той же строки, что предъявлена, и тем же
    // приёмом, каким его считает хранилище ключей: второй способ «узнать
    // ключ» здесь завести было бы ровно «две меры на один вопрос».
    let print = crate::agentkey::fingerprint_of(key.as_deref().unwrap_or_default());
    let body = match body.collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return Ok(words(400, NOT_ONE_MESSAGE)),
    };
    if knocking {
        if let Err((code, text)) = knock(&keys, &serve, &waiting, &card, &print, &body).await {
            return Ok(words(code, text));
        }
        // **Карточку могли переключить, пока человек думал** (пункт 3 «на что
        // смотреть ревьюеру»), и спрашивается это ТОЙ ЖЕ мерой, что до стука
        // (`Serve::is_for` — единственная в крейте). Слова те же, что у чужого
        // ключа: клиент пришёл за базой, которой эта машина больше не
        // обслуживает, и рассказывать ему, какая карточка стала текущей,
        // незачем.
        //
        // Удостоверение при этом остаётся записанным, и это правда, а не
        // недосмотр: человек ответил «разрешить» про КЛИЕНТА, а не про минуту
        // — вернут карточку, и он войдёт без нового стука.
        if !serve.is_for(&card) {
            return Ok(words(401, NO_KEY));
        }
    }
    match talk(&children, &keys, &serve, &card, &print, &body).await {
        // Уведомление принято, отвечать нечем — 202 без тела, как велит
        // договор провода.
        Ok(None) => Ok(hyper::Response::builder().status(202).body(http_body_util::Full::default()).expect("пустой ответ")),
        Ok(Some(json)) => Ok(answer_body(json, sse)),
        Err((code, text)) => Ok(words(code, text)),
    }
}

/// Слушатель агентского клиента: принимает на каждом из `listeners` и ведёт
/// каждый запрос в мост.
///
/// **Адресов несколько, а слушатель один.** Петля — это ДВА семейства (спека,
/// 1.1: иначе логический порт заберёт сосед), и собирает их
/// `listen::bind_loopback_all` по единственному в крейте списку адресов петли
/// (`listen::LOOPBACK`) — тому же, по которому мерит занятость проба подбора
/// третьего порта. Отсюда и список вместо одного адреса: ответ «в сети»
/// (задача 5) принесёт сюда адрес сегмента тем же списком.
///
/// Останавливается по `stop` — тому же, которым останавливается весь сеанс:
/// выключили доступ к 1С, значит выключено и это (догма владельца 26.10), и
/// порт отпущен целиком.
pub async fn serve_http(
    listeners: Vec<tokio::net::TcpListener>,
    keys: Arc<Keys>,
    serve: Arc<Serve>,
    waiting: Requests,
    stop: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String> {
    serve_on(listeners, keys, serve, waiting, Arc::new(Children::default()), stop).await
}

/// То же, но с уже заведённой снаружи картой живых мостов — ею тест смотрит,
/// ушёл ли ребёнок (`Children::live`). Боевому вызывающему эта ручка не нужна:
/// карта принадлежит слушателю и живёт ровно столько, сколько он.
pub(crate) async fn serve_on(
    listeners: Vec<tokio::net::TcpListener>,
    keys: Arc<Keys>,
    serve: Arc<Serve>,
    waiting: Requests,
    children: Arc<Children>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String> {
    if listeners.is_empty() {
        return Err("слушать агентский клиент негде: ни одного адреса не занято".to_string());
    }
    let mut accepting = Vec::new();
    // Такт уборки: своя задача, и она не ждёт запросов вовсе — иначе правило
    // `IDLE` не срабатывало бы именно в своём случае (человек ушёл, клиент
    // закрыт, запросов больше нет). Снимается она тем же `stop`, что и приём.
    {
        let (serve, children) = (serve.clone(), children.clone());
        let mut stop = stop.clone();
        accepting.push(tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(SWEEP_EVERY) => drop(children.sweep(&serve)),
                    _ = stop.changed() => if *stop.borrow() { return },
                }
            }
        }));
    }
    for listener in listeners {
        let (keys, serve, waiting, children) = (keys.clone(), serve.clone(), waiting.clone(), children.clone());
        let mut stop = stop.clone();
        accepting.push(tokio::spawn(async move {
            let mut errors = 0u32;
            loop {
                tokio::select! {
                    r = listener.accept() => match r {
                        Ok((stream, _)) => {
                            errors = 0;
                            let (keys, serve, waiting, children) = (keys.clone(), serve.clone(), waiting.clone(), children.clone());
                            let io = hyper_util::rt::TokioIo::new(stream);
                            tokio::spawn(async move {
                                let service = hyper::service::service_fn(move |req| {
                                    answer(req, keys.clone(), serve.clone(), waiting.clone(), children.clone())
                                });
                                // Причина с провода — человеку не говорится: он
                                // её не чинит, а свой клиент о разрыве узнаёт
                                // сам (закон окна, «причина с провода — в
                                // отладочный след»).
                                if let Err(e) = hyper::server::conn::http1::Builder::new().serve_connection(io, service).await {
                                    crate::debug::aside(|| format!("слушатель агента: соединение кончилось — {e}"));
                                }
                            });
                        }
                        Err(_) => {
                            // Тот же порог и та же пауза, что у пары портов
                            // (`listen`): вопрос один — после скольких подряд
                            // отказов приёма сдаваться.
                            errors += 1;
                            if errors >= crate::listen::MAX_ACCEPT_ERRORS {
                                return;
                            }
                            tokio::time::sleep(crate::listen::ACCEPT_ERROR_PAUSE).await;
                        }
                    },
                    _ = stop.changed() => if *stop.borrow() { return },
                }
            }
        }));
    }
    while !*stop.borrow() {
        if stop.changed().await.is_err() {
            break;
        }
    }
    for task in &accepting {
        task.abort();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::agentkey::Keys;
    use common::kit::Kit;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

    /// `Kit` без настоящего комплекта: бинарей `mcp-1c` в нём нет — ровно то,
    /// что нужно тесту, которому важен ответ слушателя, а не живая 1С. Тот же
    /// приём, что у `listen::tests::fake_kit`.
    fn fake_kit() -> (Kit, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("onec-http-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (Kit::at(&dir), dir)
    }

    /// Сырой запрос по проводу и сырой ответ: отвечает ли слушатель правдой,
    /// проверяется тем же, чем его спросит чужой клиент, — текстом HTTP, а не
    /// нашим же разбором.
    ///
    /// `Connection: close` затем, что ответ читается до конца потока: иначе
    /// hyper держал бы соединение открытым, и чтение не кончилось бы никогда.
    async fn ask_raw(port: u16, line: &str, head: &str, body: &str) -> (u16, String) {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!("{line} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n{head}\r\n{body}", body.len());
        s.write_all(req.as_bytes()).await.unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).await.unwrap();
        let code = raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        (code, raw)
    }

    /// `POST /mcp` с ключом (или без него, когда `key` пуст) — обычный запрос
    /// обычного клиента.
    async fn ask(port: u16, key: Option<&str>, body: &str) -> (u16, String) {
        let head = key.map(|k| format!("Authorization: Bearer {k}\r\n")).unwrap_or_default();
        ask_raw(port, "POST /mcp", &head, body).await
    }

    /// Тело ответа — то, что человек увидит в своём клиенте.
    fn said(raw: &str) -> &str {
        raw.split("\r\n\r\n").nth(1).unwrap_or("")
    }

    /// Слова человеку — без латиницы (закон окна: причина с провода уходит в
    /// отладочный след, а на экран идут слова).
    fn no_latin(raw: &str) {
        let body = said(raw);
        assert!(!body.chars().any(|c| c.is_ascii_alphabetic()), "латиницы в словах человеку нет: {body}");
    }

    /// Живой слушатель на тестовом порту со своими ключами и своим `Serve`.
    ///
    /// `cards` — имена карточек; первая становится текущей (`cfg::cfg_with`).
    struct Stand {
        port: u16,
        keys: Arc<Keys>,
        /// Каталог состояния стенда — тесту, которому нужен сам файл ключей
        /// (а не то, что он в себе держит).
        state: std::path::PathBuf,
        cfg: crate::session::Live,
        dir: std::path::PathBuf,
        stop: tokio::sync::watch::Sender<bool>,
        serve: Arc<crate::session::Serve>,
        children: Arc<super::Children>,
        /// Общий список заявок — тот самый, который в живой программе читает
        /// окно и которым отвечает набранная команда. Стук местного клиента
        /// встаёт сюда (`super::knock`).
        waiting: crate::enroll::Requests,
    }

    impl Stand {
        async fn with(cards: &[&str]) -> Stand {
            let port = crate::ports::test_port();
            let (kit, dir) = fake_kit();
            let keys = Arc::new(Keys::open(kit.state()).unwrap());
            let cfg = crate::session::Live::new(crate::cfg::cfg_with(cards));
            let ports = crate::cfg::Ports { mcp: crate::ports::test_port(), vrunner: crate::ports::test_port(), agent: port };
            let serve =
                Arc::new(crate::session::Serve::shared(cfg.clone(), &kit, Arc::new(|_| {}), ports, Arc::new(AtomicBool::new(true))));
            let (stop, stop_rx) = tokio::sync::watch::channel(false);
            let listeners = crate::listen::bind_loopback_all(port).await.unwrap();
            let children = Arc::new(super::Children::default());
            let waiting = crate::enroll::Requests::default();
            let (k, s, w, c) = (keys.clone(), serve.clone(), waiting.clone(), children.clone());
            tokio::spawn(async move { super::serve_on(listeners, k, s, w, c, stop_rx).await });
            // Слушатель уже занял порт к этой минуте: `bind` случился до `spawn`.
            Stand { port, keys, state: kit.state().to_path_buf(), cfg, dir, stop, serve, children, waiting }
        }

        async fn one_card() -> Stand {
            Stand::with(&["Buh"]).await
        }

        /// Ключ УЖЕ ОДОБРЕННОГО клиента: приглашение выдано и стало
        /// удостоверением той же единственной дорогой, какой его пишет ответ
        /// человека (`agentkey::Keys::approve` — у неё один вызывающий,
        /// `enroll::Taken::apply`).
        ///
        /// Нужен почти всем тестам этого файла: по приглашению в мост больше не
        /// ходят вовсе — по нему СТУЧАТСЯ (спека, 2.5).
        fn approved(&self, card: &crate::cfg::CardId, says_name: &str) -> String {
            let key = self.keys.issue(card).unwrap().key;
            self.keys
                .approve(&crate::agentkey::fingerprint_of(&key), &says_name.into(), std::time::SystemTime::now())
                .expect("свежее приглашение обязано одобряться");
            key
        }

        fn card(&self, name: &str) -> crate::cfg::CardId {
            self.cfg.get().1.by_name(name).expect("карточка стенда").id()
        }

        /// Сделать карточку `name` текущей — то же, что делает человек в окне.
        fn make_current(&self, name: &str) {
            let mut c = self.cfg.get().1;
            c.current = name.to_string();
            self.cfg.set(c);
        }
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = self.stop.send(true);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Запрос без ключа — отказ СЛОВАМИ, и слова без латиницы: человек читает
    /// их в своём агентском клиенте, а не в отладочном следе (закон окна).
    #[tokio::test]
    async fn a_request_without_a_key_is_refused_in_words() {
        let stand = Stand::one_card().await;
        let (code, raw) = ask(stand.port, None, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert_eq!(code, 401, "{raw}");
        assert!(raw.contains(super::NO_KEY), "{raw}");
        no_latin(&raw);
    }

    /// Чужой ключ — ТЕ ЖЕ слова, что и «ключа нет»: отказ не должен становиться
    /// способом перебирать чужие строки (спека, 2.4). Сверяется именно
    /// совпадение текстов, а не то, что оба отказа «какие-нибудь»: разойдись
    /// они однажды, и перебор стал бы возможен молча.
    #[tokio::test]
    async fn a_foreign_key_is_refused_in_the_very_same_words() {
        let stand = Stand::one_card().await;
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let (no_key_code, no_key_raw) = ask(stand.port, None, body).await;
        let (code, raw) = ask(stand.port, Some("этой-строки-мы-не-выдавали"), body).await;
        assert_eq!(code, no_key_code, "{raw}");
        assert_eq!(said(&raw), said(&no_key_raw), "слова у обоих отказов одни");
        no_latin(&raw);
    }

    /// Ключ НЕ текущей карточки — отказ словами. Полей адреса и ключа у
    /// нетекущей карточки не показывается вовсе (`gui::panel::local_access`),
    /// но дорога обязана
    /// отказать, а не увести клиента в базу, которую обслуживают сейчас: иначе
    /// ключ одной карточки открывал бы базу другой.
    #[tokio::test]
    async fn a_key_of_a_card_that_is_not_current_is_refused_in_words() {
        let stand = Stand::with(&["Buh", "Zup"]).await;
        let theirs = stand.keys.issue(&stand.card("Zup")).unwrap().key;
        let (code, raw) = ask(stand.port, Some(&theirs), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert_eq!(code, 401, "{raw}");
        assert!(raw.contains(super::NO_KEY), "{raw}");
        no_latin(&raw);
    }

    /// Иной путь — 404 и НИ СЛОВА тела: сказать нечего, а объяснять чужому
    /// сканеру устройство программы незачем (спека, 1.1).
    #[tokio::test]
    async fn another_path_gets_no_body_at_all() {
        let stand = Stand::one_card().await;
        let (code, raw) = ask_raw(stand.port, "POST /чего-нибудь", "", "").await;
        assert_eq!(code, 404, "{raw}");
        assert_eq!(said(&raw), "", "{raw}");
    }

    /// `GET /mcp` — 405: потока, который мы могли бы наполнять сами, у этой
    /// дороги нет вовсе (спека, 1.2), и обещать его нельзя.
    #[tokio::test]
    async fn a_get_on_our_path_is_refused_as_the_wrong_way() {
        let stand = Stand::one_card().await;
        let (code, raw) = ask_raw(stand.port, "GET /mcp", "", "").await;
        assert_eq!(code, 405, "{raw}");
        // Имена заголовков hyper печатает строчными — ищем не по виду, а по
        // смыслу: сказано ли, каким способом сюда обращаются.
        assert!(raw.to_lowercase().contains("allow: post"), "{raw}");
        no_latin(&raw);
    }

    /// Фиктивный `mcp-1c` на том конце посаженной трубы: читает строку,
    /// отвечает на неё СВОИМ номером — и перед ответом шлёт чужое уведомление,
    /// чтобы было видно, что ждут не первую попавшуюся строку.
    ///
    /// Живёт, пока труба жива; конец потока — повод уйти, а не паника: им
    /// кончаются тесты, роняющие свою половину нарочно.
    fn fake_child(pipe: tokio::io::DuplexStream) -> tokio::task::JoinHandle<Vec<String>> {
        tokio::spawn(async move {
            let (rd, mut wr) = tokio::io::split(pipe);
            let mut rd = tokio::io::BufReader::new(rd);
            let mut heard = Vec::new();
            loop {
                let mut line = String::new();
                match rd.read_line(&mut line).await {
                    Ok(n) if n > 0 => {}
                    _ => return heard,
                }
                heard.push(line.clone());
                let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                let Some(id) = msg.get("id").filter(|v| !v.is_null()) else { continue };
                let say = format!(
                    "{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{{}}}}\n\
                     {{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":[\"справочники\"]}}}}\n"
                );
                if wr.write_all(say.as_bytes()).await.is_err() {
                    return heard;
                }
            }
        })
    }

    /// **Весь успешный путь — от провода до ответа моста.** Дыра, найденная
    /// ревью задачи 3: ни один тест не доходил до моста вовсе, и вся середина
    /// дороги (пересборка строки, ожидание ответа со своим номером, тело
    /// ответа) держалась на одном чтении глазами.
    ///
    /// Проверяется здесь по порядку: тело приходит мосту ОДНОЙ строкой, хотя
    /// клиент прислал красиво напечатанный JSON (мост читает поток построчно —
    /// связка строк уехала бы ему как пять не-сообщений); чужое уведомление
    /// сервера не принимается за ответ; ответ возвращается клиенту телом
    /// `application/json`.
    #[tokio::test]
    async fn a_whole_conversation_reaches_the_bridge_and_the_answer_comes_back() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let child = fake_child(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));

        // Красиво напечатанный JSON — ровно то, что пришлёт клиент, которому
        // так удобнее.
        let pretty = "{\n  \"jsonrpc\": \"2.0\",\n  \"id\": 7,\n  \"method\": \"tools/list\"\n}";
        let (code, raw) = ask(stand.port, Some(&key), pretty).await;
        assert_eq!(code, 200, "{raw}");
        assert!(raw.to_lowercase().contains("content-type: application/json"), "{raw}");
        let answer: serde_json::Value = serde_json::from_str(said(&raw)).unwrap_or_else(|e| panic!("{e}: {raw}"));
        assert_eq!(answer["id"], 7, "ответ со СВОИМ номером, а не первая строка моста: {raw}");
        assert_eq!(answer["result"]["tools"][0], "справочники", "{raw}");

        // Мост услышал одну строку, и в ней то же сообщение.
        drop(stand);
        let heard = child.await.unwrap();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0].matches('\n').count(), 1, "мосту уехала ОДНА строка, а не пять: {heard:?}");
        let sent: serde_json::Value = serde_json::from_str(&heard[0]).unwrap();
        assert_eq!(sent["method"], "tools/list", "{heard:?}");
    }

    /// Тот же ответ, но потоком событий — по `Accept` клиента (спека, 1.2).
    /// Одно событие и конец: своего потока, который мы наполняли бы сами, у
    /// этой дороги нет (`GET /mcp` — 405).
    #[tokio::test]
    async fn the_same_answer_goes_as_one_event_when_the_client_asks_for_a_stream() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let _child = fake_child(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));

        let head = format!("Authorization: Bearer {key}\r\nAccept: text/event-stream\r\n");
        let (code, raw) = ask_raw(stand.port, "POST /mcp", &head, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert_eq!(code, 200, "{raw}");
        assert!(raw.to_lowercase().contains("content-type: text/event-stream"), "{raw}");
        let body = said(&raw);
        assert!(body.starts_with("data: ") && body.ends_with("\n\n"), "одно событие и конец: {body}");
        assert!(body.contains("\"id\":1"), "{body}");
    }

    /// Уведомление (сообщение без номера) — 202 и НИ СЛОВА тела: ответа на
    /// него не бывает вовсе, и ждать его значило бы висеть до `ANSWER_WAIT` на
    /// каждом `notifications/initialized`.
    #[tokio::test]
    async fn a_notification_is_taken_without_an_answer() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let child = fake_child(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));

        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;
        assert_eq!(code, 202, "{raw}");
        assert_eq!(said(&raw), "", "{raw}");
        // И мосту оно всё-таки уехало: 202 — это «принято», а не «выброшено».
        drop(stand);
        let heard = child.await.unwrap();
        assert!(heard.iter().any(|l| l.contains("notifications/initialized")), "{heard:?}");
    }

    /// Тело, которое не одно сообщение, — отказ СЛОВАМИ (`NOT_ONE_MESSAGE`), и
    /// обе причины разом: не разобралось вовсе и разобралось, но не в
    /// сообщение. Вторая половина — та самая, которую можно было снять, и
    /// прогон остался бы зелёным (дыра, найденная ревью задачи 3).
    #[tokio::test]
    async fn a_body_that_is_not_one_message_is_refused_in_words() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let _child = fake_child(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));

        for body in ["", "не json вовсе", r#"[{"jsonrpc":"2.0","id":1,"method":"tools/list"}]"#, "42"] {
            let (code, raw) = ask(stand.port, Some(&key), body).await;
            assert_eq!(code, 400, "тело {body:?}: {raw}");
            assert!(raw.contains(super::NOT_ONE_MESSAGE), "тело {body:?}: {raw}");
            no_latin(&raw);
        }
    }

    /// Мост умолк на середине — отказ словами (`NO_ANSWER`), а труба
    /// забывается: оставить её значило бы отдать недочитанный ответ
    /// СЛЕДУЮЩЕМУ запросу, то есть ответить не тому (см. `ANSWER_WAIT`).
    #[tokio::test]
    async fn a_bridge_that_falls_silent_is_answered_in_words_and_its_pipe_forgotten() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        // Второй конец трубы роняется сразу: для `talk` это конец потока.
        drop(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));
        assert_eq!(stand.children.live(), 1);

        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert_eq!(code, 503, "{raw}");
        assert!(raw.contains(super::NO_ANSWER), "{raw}");
        no_latin(&raw);
        assert_eq!(stand.children.live(), 0, "труба оборванного разговора забыта, а не отдана следующему запросу");
    }

    /// Ключи карточек не прочитались — это НАША беда, и у неё свои слова
    /// (`NOT_SURE`), а не «ключ не подошёл»: занятый или нечитаемый файл — это
    /// «не знаю», и сворачивать его в отказ пришедшему значило бы лгать ему о
    /// его же ключе (`Keys::knocking`).
    ///
    /// Нечитаемость ставится каталогом на месте файла: чтение такого пути
    /// отвечает ошибкой, не «файла нет», — то есть ровно тем, чем отвечает
    /// занятый или испорченный правами файл в жизни.
    #[tokio::test]
    async fn keys_that_cannot_be_read_are_our_trouble_not_the_callers() {
        let stand = Stand::one_card().await;
        let key = stand.keys.issue(&stand.card("Buh")).unwrap().key;
        let path = stand.state.join("agentkey.toml");
        std::fs::remove_file(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        std::fs::create_dir(&path).unwrap();

        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert_eq!(code, 503, "{raw}");
        assert!(raw.contains(super::NOT_SURE), "{raw}");
        no_latin(&raw);
    }

    /// **Потолок «только чтение» действует и на этой дороге** (проверка 3
    /// спеки). Своего ослабления у неё нет: поток приносит потолок ТОЙ стороны,
    /// а той стороны здесь нет вовсе — значит действует потолок машины, и
    /// ребёнку он уезжает ключом `--access` при сборке команды.
    ///
    /// Сверяется сама команда, а не признак рядом с ней: признак мог бы
    /// совпасть, а ключ до ребёнка не доехать — и потолок остался бы словом в
    /// настройках.
    #[test]
    fn the_read_only_ceiling_reaches_the_child_of_this_road_too() {
        let kit = common::kit::Kit::at(std::path::Path::new("."));
        for (access, want) in [("read_only", "read_only"), ("read_write", "read_write")] {
            let cfg = crate::cfg::filled_for_test().with_access(access);
            // То же, что делает `Serve::serve` с потоком агентского клиента.
            let tightened = crate::session::tightened(&cfg, crate::session::agent_client_ceiling());
            let cmd = crate::bridge::mcp_command(&tightened, &kit);
            let argv: Vec<String> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert!(argv.windows(2).any(|w| w == ["--access", want]), "{access}: {argv:?}");
        }
    }

    /// **Срок простоя сметает ребёнка БЕЗ единого запроса** — находка 4 ревью
    /// задачи 3. Уборка звалась только из `pipe_for`, то есть на запрос, а
    /// случай её ровно обратный: человек ушёл, клиент закрыт, запросов больше
    /// не будет. `mcp-1c` и сеанс 1С под ним жили бы тогда до выключения
    /// доступа, держа единственную лицензию файловой базы.
    ///
    /// Часы здесь — рантайма (`start_paused`): ждать настоящие полчаса тест не
    /// может, а подменять сам срок значило бы проверять не то правило, которое
    /// работает в бою.
    #[tokio::test(start_paused = true)]
    async fn the_idle_deadline_sweeps_a_child_with_no_request_at_all() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let _child = fake_child(stand.children.plant(&card, &crate::agentkey::fingerprint_of(&key)));
        assert_eq!(stand.children.live(), 1);

        tokio::time::sleep(super::IDLE + super::SWEEP_EVERY * 2).await;
        assert_eq!(stand.children.live(), 0, "уборка нашла простоявшего сама, без запроса");
    }

    /// **`ANSWER_WAIT` обязан быть КОРОЧЕ `IDLE`** (мелочь 4 ревью задачи 3).
    /// Разговор по трубе длится до `ANSWER_WAIT`, а уборка снимает запись после
    /// `IDLE` молчания. Поменяй их местами — и уборка вымела бы запись клиента,
    /// пока по его трубе идёт разговор; следующий запрос поднял бы ВТОРОГО
    /// ребёнка на то же удостоверение, то есть второе рукопожатие и второй
    /// сеанс 1С на одного клиента — ровно то, от чего ребёнок заведён на
    /// клиента (спека, 1.2).
    #[test]
    fn the_idle_deadline_outlives_the_wait_for_one_answer() {
        assert!(
            super::ANSWER_WAIT < super::IDLE,
            "срок одного ответа ({:?}) обязан быть короче срока простоя ({:?})",
            super::ANSWER_WAIT,
            super::IDLE
        );
    }

    /// **У двух одобренных клиентов одной карточки — два своих ребёнка** (шаг 7
    /// плана; спека, 1.2 и 2.5). Прежде ребёнок был один на карточку, и второму
    /// клиенту отказывали словами «этим ключом уже работают»; теперь клиентов у
    /// карточки сколько угодно, и держать их в одном ребёнке нельзя — мост
    /// держит ОДНО рукопожатие и помечает незавершённые вызовы номером
    /// JSON-RPC, то есть номера столкнулись бы и ответ уехал бы не тому.
    ///
    /// Сверяется не только ЧИСЛО живых мостов, но и то, что труба у каждого
    /// СВОЯ: одно число сошлось бы и у двух записей на одну трубу.
    #[tokio::test]
    async fn two_approved_clients_get_their_own_children() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let first = crate::agentkey::fingerprint_of(&stand.approved(&card, "Первый"));
        let second = crate::agentkey::fingerprint_of(&stand.approved(&card, "Второй"));
        assert_ne!(first, second, "два клиента — два отпечатка");

        let (one, raised) = stand.children.pipe_for(&card, &first, &stand.serve);
        assert!(raised, "первый спрос поднимает мост");
        let (two, raised) = stand.children.pipe_for(&card, &second, &stand.serve);
        assert!(raised, "и второй клиент поднимает СВОЙ, а не достаёт чужой");
        assert_eq!(stand.children.live(), 2, "оба живы разом");
        assert!(!Arc::ptr_eq(&one, &two), "и трубы у них разные, а не одна на двоих");

        // Повторный спрос того же клиента мост не поднимает заново: один живой
        // ребёнок на клиента, а не на запрос.
        let (again, raised) = stand.children.pipe_for(&card, &first, &stand.serve);
        assert!(!raised, "второй спрос идёт в того же ребёнка");
        assert!(Arc::ptr_eq(&one, &again), "и в ту же трубу");
        assert_eq!(stand.children.live(), 2);
    }

    /// **Перезапущенный клиент разрешение не теряет** (шаг 8 плана; решение
    /// владельца 10.12 — его вопрос «а если клиент выключили и включили, будет
    /// дальше работать?»): он приходит новым соединением, своей очереди к
    /// человеку не занимает и попадает в СВОЕГО же ребёнка — личность у него
    /// ключ, а не разговор.
    ///
    /// **Сеанса MCP (`Mcp-Session-Id`) эта дорога не выдаёт**, и шаг 8 плана
    /// обещал обратное — расхождение названо вслух (довод целиком у
    /// `Children`): ключ приезжает на каждом запросе и на вопрос «какому
    /// ребёнку отдать» отвечает сам, а второй ответчик на один вопрос — главный
    /// разряд дефектов этого дерева. Сверяется это здесь же: заголовка сеанса в
    /// ответе нет, и клиент, значит, не вправе его присылать.
    #[tokio::test]
    async fn a_restarted_client_keeps_its_permission_and_its_child() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let print = crate::agentkey::fingerprint_of(&key);
        let _child = fake_child(stand.children.plant(&card, &print));

        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let (code, raw) = ask(stand.port, Some(&key), body).await;
        assert_eq!(code, 200, "{raw}");
        assert!(!raw.to_lowercase().contains("mcp-session-id"), "сеанса эта дорога не выдаёт: {raw}");

        // «Перезапустился» — это новое соединение с тем же ключом и без всякой
        // памяти о прошлом разговоре. Ровно так приходит и заново открытый
        // клиент.
        let (code, raw) = ask(stand.port, Some(&key), body).await;
        assert_eq!(code, 200, "по тому же ключу он входит без стука: {raw}");
        assert!(stand.waiting.lock().is_empty(), "и очереди к человеку не занимает");
        assert_eq!(stand.children.live(), 1, "и ребёнок у него тот же, а не второй");
    }

    /// Человек сменил текущую карточку — ребёнок прежней уходит (пункт 2 «на
    /// что смотреть ревьюеру»): иначе клиент продолжил бы работать с базой,
    /// которую уже отключили.
    ///
    /// Мера — та же `Serve::is_for`, которой пользуются и прочие дороги
    /// (`session::Open::is_for`), и спрашивается она у живой ячейки параметров:
    /// снимок, сделанный при подъёме, отвечал бы «наша» и после переключения.
    #[tokio::test]
    async fn switching_the_current_card_drops_the_child() {
        let stand = Stand::with(&["Buh", "Zup"]).await;
        let buh = stand.card("Buh");
        let print = crate::agentkey::fingerprint_of(&stand.approved(&buh, "Клиент"));
        let (_, raised) = stand.children.pipe_for(&buh, &print, &stand.serve);
        assert!(raised, "первый спрос поднимает мост");
        assert_eq!(stand.children.live(), 1);

        stand.make_current("Zup");
        let zup = stand.card("Zup");
        let zup_print = crate::agentkey::fingerprint_of(&stand.approved(&zup, "Клиент"));
        stand.children.pipe_for(&zup, &zup_print, &stand.serve);
        assert_eq!(stand.children.live(), 1, "ребёнок клиента прежней карточки ушёл, а не остался вторым");
    }

    /// Дождаться стука в ОБЩЕМ списке заявок — там, где его увидит человек, — и
    /// отдать полную строку личности: ею заявку и адресуют (`enroll::names`).
    ///
    /// Опрос, а не подписка: подписки у списка нет ни у окна (оно спрашивает
    /// его отрисовкой и тактом), ни у управляющей двери, и заводить её ради
    /// прогона значило бы проверять не ту дорогу. Предел по времени — чтобы
    /// поломка КРАСНЕЛА, а не вешала прогон.
    async fn knocked(waiting: &crate::enroll::Requests) -> String {
        for _ in 0..600 {
            if let Some(who) = waiting.lock().iter().find(|p| p.reachable()).map(|p| p.request.who.full()) {
                return who;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("стук обязан встать в общий список заявок");
    }

    /// **Приглашение — это стук, и клиент ждёт человека** (спека, 2.5; шаг 1
    /// задачи 3). По порядку: запрос не отвечен, пока в списке не ответили
    /// «Разрешить»; на экран уехало то, чем клиент назвался; после ответа
    /// запрос идёт в мост, а клиент стоит в списке разрешённых.
    ///
    /// Отвечается заявка той же единственной дорогой, какой на неё отвечают и
    /// окно, и набранная команда (`enroll::Requests::answer` → `Taken::apply`):
    /// второго способа ответить человеку в продукте нет.
    #[tokio::test]
    async fn an_invited_client_waits_for_the_person_and_then_gets_in() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.keys.issue(&card).unwrap().key;
        let print = crate::agentkey::fingerprint_of(&key);
        let _child = fake_child(stand.children.plant(&card, &print));

        let waiting = stand.waiting.clone();
        let answered = tokio::spawn(async move {
            let who = knocked(&waiting).await;
            // Самоназвание, которое человек увидел бы на экране, — чужие слова
            // из рукопожатия, и они доехали сюда вместе с заявкой.
            let said = waiting
                .lock()
                .iter()
                .find_map(|p| match &p.request.about {
                    crate::enroll::About::LocalAgent { says_name, card_name, .. } => {
                        Some((says_name.as_str().to_string(), card_name.clone()))
                    }
                    _ => None,
                })
                .expect("стук местного клиента — свой род заявки, а не партнёрская");
            waiting.answer(&who, crate::enroll::Whose::Any, crate::enroll::Decision::Allow).expect("ответ обязан примениться");
            (who, said)
        });

        let (code, raw) = ask(
            stand.port,
            Some(&key),
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"Клиент владельца"}}}"#,
        )
        .await;
        assert_eq!(code, 200, "после «Разрешить» запрос идёт дальше, в мост: {raw}");
        let (who, (said, card_name)) = answered.await.unwrap();
        assert_eq!(who, print, "заявка адресована ПОЛНЫМ отпечатком ключа, а не узлом и не коротким хвостом");
        assert_eq!(said, "Клиент владельца", "самоназвание из рукопожатия MCP доехало до экрана");
        assert_eq!(card_name, "Buh", "и карточка названа той, чей ключ предъявлен");

        let listed = stand.keys.clients(&card).unwrap();
        assert_eq!(listed.len(), 1, "клиент стоит в списке разрешённых: {listed:?}");
        assert_eq!(listed[0].print, print);
        assert_eq!(listed[0].says_name.as_str(), "Клиент владельца");
    }

    /// **Отклонили и не ответили — для клиента кончается одинаково** (шаг 4;
    /// пункт 2 «на что смотреть ревьюеру»): отказ СЛОВАМИ, и записи в списке
    /// разрешённых не появляется ни в том случае, ни в другом.
    ///
    /// Молчание ставится роняемой заявкой, а не настоящими пятью минутами:
    /// заявка, которой больше некуда отвечать, — это ровно то, чем кончается
    /// вышедший срок (`Pending::reachable`), и уборка снимает её тем же
    /// признаком. Ждать `enroll::DECISION` прогон не станет, а подменять сам
    /// срок значило бы проверять не то правило, которое работает в бою.
    #[tokio::test]
    async fn a_refusal_and_a_silence_end_the_same_way_for_the_client() {
        for silence in [false, true] {
            let stand = Stand::one_card().await;
            let card = stand.card("Buh");
            let key = stand.keys.issue(&card).unwrap().key;

            let waiting = stand.waiting.clone();
            let answered = tokio::spawn(async move {
                let who = knocked(&waiting).await;
                if silence {
                    // Человек не ответил вовсе: заявка уходит со списка, и
                    // отвечать по ней больше некуда.
                    waiting.lock().clear();
                } else {
                    waiting.answer(&who, crate::enroll::Whose::Any, crate::enroll::Decision::Deny).expect("отказ — тоже ответ");
                }
            });

            let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await;
            answered.await.unwrap();
            assert_eq!(code, 403, "молчание={silence}: {raw}");
            let words = if silence { super::WAITED_TOO_LONG } else { super::REFUSED_BY_PERSON };
            assert!(raw.contains(words), "молчание={silence}: {raw}");
            no_latin(&raw);
            assert!(stand.keys.clients(&card).unwrap().is_empty(), "молчание={silence}: в списке разрешённых никого");
            assert_eq!(stand.children.live(), 0, "молчание={silence}: и ребёнка не поднимали");
        }
    }

    /// **Карточку переключили, пока клиент ждёт ответа** — он не входит (шаг 5;
    /// пункт 3 «на что смотреть ревьюеру»): база, за которой он пришёл, этой
    /// машиной больше не обслуживается.
    ///
    /// Мера та же, что до стука, — `session::Serve::is_for`, единственная в
    /// крейте; слова те же, что у чужого ключа. А удостоверение остаётся
    /// записанным: человек ответил «разрешить» про КЛИЕНТА, и вернут карточку —
    /// он войдёт без нового стука.
    #[tokio::test]
    async fn switching_the_current_card_while_a_client_waits_does_not_let_it_in() {
        let stand = Stand::with(&["Buh", "Zup"]).await;
        let card = stand.card("Buh");
        let key = stand.keys.issue(&card).unwrap().key;

        let waiting = stand.waiting.clone();
        let cfg = stand.cfg.clone();
        let answered = tokio::spawn(async move {
            let who = knocked(&waiting).await;
            // Человек переключил текущую карточку и только потом ответил.
            let mut c = cfg.get().1;
            c.current = "Zup".to_string();
            cfg.set(c);
            waiting.answer(&who, crate::enroll::Whose::Any, crate::enroll::Decision::Allow).expect("ответ обязан примениться");
        });

        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await;
        answered.await.unwrap();
        assert_eq!(code, 401, "{raw}");
        assert!(raw.contains(super::NO_KEY), "и слова те же, что у чужого ключа: {raw}");
        no_latin(&raw);
        assert_eq!(stand.children.live(), 0, "в базу, которую уже не обслуживают, его не пустили");
        assert_eq!(stand.keys.clients(&card).unwrap().len(), 1, "а разрешение, которое человек дал, записано: оно про клиента");
    }

    /// **Одобренный клиент проходит без стука и после перезапуска программы**
    /// (шаг 6; пункт 4 «на что смотреть ревьюеру»): его держит список на диске,
    /// а не память процесса.
    ///
    /// Перезапуск ставится СВЕЖИМ `Keys` на том же каталоге состояния — ровно
    /// то, что делает заново запущенная программа. Своей памяти у хранилища
    /// нет вовсе (докстрока `agentkey::shared`), и этот тест сторожит, чтобы
    /// она не завелась снова.
    #[tokio::test]
    async fn an_approved_client_is_let_in_without_a_knock_after_a_restart() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.approved(&card, "Клиент владельца");
        let print = crate::agentkey::fingerprint_of(&key);

        let after_restart = Keys::open(&stand.state).expect("хранилище открывается заново, как при запуске программы");
        assert_eq!(
            after_restart.knocking(&key, std::time::SystemTime::now()).unwrap(),
            crate::agentkey::Knock::Approved(after_restart.clients(&card).unwrap().remove(0)),
            "свежее хранилище узнаёт одобренного — и это не стук"
        );

        let _child = fake_child(stand.children.plant(&card, &print));
        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await;
        assert_eq!(code, 200, "{raw}");
        assert!(stand.waiting.lock().is_empty(), "и человека ни о чём не спросили");
    }

    /// **Три отказа 401 — ПОБАЙТОВО одни** (шаг 10; пункт 1 «на что смотреть
    /// ревьюеру»): ключа нет вовсе, ключ не наш, приглашение протухло.
    ///
    /// Сегодня эти случаи сведены ВАРИАНТОМ хранилища (`Knock::Unknown`), и это
    /// верная одна мера — но на уровне самого ОТКАЗА теста не было, а эту ветвь
    /// делит стук: разойдись слова, и отказ стал бы способом перебирать чужие
    /// строки, узнавая, какая из них «почти подошла» (спека, 2.4). Сверяется и
    /// код ответа, и тело.
    #[tokio::test]
    async fn an_expired_invitation_and_a_stranger_string_are_refused_byte_for_byte_alike() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        // Протухшее приглашение: выдано вчера. Часы здесь не сдвигаются — файл
        // состояния пишется с отметкой выдачи, и тест ставит ровно её.
        let stale = stand.keys.issue(&card).unwrap().key;
        let path = stand.state.join("agentkey.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        let long_ago = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .saturating_sub(crate::ticket::LIFETIME + Duration::from_secs(60))
            .as_secs();
        let aged = text.lines().map(|l| if l.starts_with("issued") { format!("issued = {long_ago}") } else { l.to_string() });
        std::fs::write(&path, aged.collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(
            stand.keys.knocking(&stale, std::time::SystemTime::now()).unwrap(),
            crate::agentkey::Knock::Unknown,
            "фикстура: приглашение и правда протухло"
        );

        let (no_key, no_key_raw) = ask(stand.port, None, body).await;
        let (foreign, foreign_raw) = ask(stand.port, Some("этой-строки-мы-не-выдавали"), body).await;
        let (expired, expired_raw) = ask(stand.port, Some(&stale), body).await;
        assert_eq!((no_key, foreign, expired), (401, 401, 401), "{expired_raw}");
        assert_eq!(said(&foreign_raw), said(&no_key_raw), "«ключ не наш» говорится словами «ключа нет»");
        assert_eq!(said(&expired_raw), said(&no_key_raw), "и протухшее приглашение — теми же, побайтово");
    }

    /// **Разрешение пишет ОДНО место, и набранная команда идёт через него же**
    /// (шаг 11). `1c-connect allow`, набранный на живой стук, оставляет клиента
    /// в `Keys::clients` ровно так же, как ответ в окне: оба отвечающих проходят
    /// через `enroll::Requests::answer` → `Taken::apply`, и удостоверение
    /// пишется там.
    ///
    /// Второй записи этого не бывает по построению: у `Keys::approve` ровно один
    /// вызывающий — то самое `apply`. Напиши разрешение у окна — на набранную
    /// команду клиент получил бы «разрешено» без удостоверения в хранилище и
    /// после перезапуска постучался бы снова (находка 5 ревью задачи 2).
    #[tokio::test]
    async fn allow_typed_in_the_command_line_writes_the_credential_just_like_the_window() {
        let stand = Stand::one_card().await;
        let card = stand.card("Buh");
        let key = stand.keys.issue(&card).unwrap().key;
        let print = crate::agentkey::fingerprint_of(&key);
        let _child = fake_child(stand.children.plant(&card, &print));

        let waiting = stand.waiting.clone();
        let typed = tokio::spawn(async move {
            let who = knocked(&waiting).await;
            // Ровно то, что делает набранный `1c-connect allow <отпечаток>`:
            // своей дороги к ответу у командной строки нет.
            crate::door::answer_for(&waiting, &crate::codes::Codes::default(), &who, None, crate::door::Said::Allow)
        });

        let (code, raw) = ask(stand.port, Some(&key), r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await;
        assert_eq!(code, 200, "{raw}");
        typed.await.unwrap().expect("набранный allow обязан ответить словами удачи");
        let listed = stand.keys.clients(&card).unwrap();
        assert_eq!(listed.len(), 1, "удостоверение записано набранной командой: {listed:?}");
        assert_eq!(listed[0].print, print);
    }

    /// Ключ принимается ОБОИМИ способами (спека, 2.2) — и это один разбор, а
    /// не два: заголовок везёт клиент владельца, строку запроса — тот, у кого
    /// отдельного поля нет.
    #[test]
    fn a_key_arrives_either_by_header_or_by_query() {
        assert_eq!(super::key_of(Some("Bearer ключ"), None).as_deref(), Some("ключ"));
        assert_eq!(super::key_of(None, Some("k=ключ")).as_deref(), Some("ключ"));
        assert_eq!(super::key_of(None, Some("что-то=1&k=ключ")).as_deref(), Some("ключ"));
        // Заголовок сильнее строки запроса: он и есть замеренная дорога.
        assert_eq!(super::key_of(Some("Bearer этот"), Some("k=тот")).as_deref(), Some("этот"));
        // Пустое — это «ключа нет», а не ключ из нуля знаков.
        assert_eq!(super::key_of(Some("Bearer    "), None), None);
        assert_eq!(super::key_of(None, Some("k=")), None);
        assert_eq!(super::key_of(None, None), None);
        // Закодированное по правилам URL раскодируется (мелочь 2 ревью задачи
        // 3): клиент, кодирующий значения не глядя, иначе получал бы «ключ не
        // подошёл» без следа почему.
        assert_eq!(super::key_of(None, Some("k=%41-%5Fz")).as_deref(), Some("A-_z"));
        assert_eq!(super::key_of(None, Some("k=%D0%BA%D0%BB%D1%8E%D1%87")).as_deref(), Some("ключ"));
        // А кодировать в base64url нечего, и такая строка остаётся собой —
        // второго поведения раскодировка не заводит.
        assert_eq!(super::key_of(None, Some("k=aB9-_x")).as_deref(), Some("aB9-_x"));
    }
}
