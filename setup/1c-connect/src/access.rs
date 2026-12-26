//! Книга рёбер: кто до какой информационной базы дотягивается и что ему при этом можно.
//!
//! Замысел: `docs/superpowers/specs/2026-12-26-access-not-connections-design.md`, разделы 3 (форма записей), 6 (функция «можно ли»), 7 (два рычага на двух концах).
//!
//! Мантра замысла: **базы бывают только мои, всё остальное — рёбра.** Отсюда две записи и ровно один ответчик на вопрос «можно ли».
//!
//! **Книга стоит РЯДОМ со старыми носителями и никем ещё не зовётся.** Сегодня на тот же вопрос отвечают сразу четверо — `cfg::Connection` (поля `mode`, `role`, `base_here`, `profile`, `tools`, `write`), `enrolled::Book`, `codes` и `agentkey::Pending`, — и снести их можно только после того, как замена есть. Порядок сноса назван в замысле, раздел 11; эта задача — первый его шаг и ни одного старого носителя не трогает.
//!
//! **Слова отказов — из словаря замысла (раздел 9).** «Информационная база», «компьютер», «этот компьютер», «доступ», «права доступа», «код доступа», «отпечаток». Слов умершей модели («соединение», «текущая», «режим», «роль», «гость», «хост») здесь нет и быть не должно даже в сообщениях о беде файла.

use crate::secrets::hex;
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Имя файла в каталоге состояния — рядом с `node.key`, `enrolled.toml`, `install.state`.
///
/// Файл СВОЙ, а не раздел в настройках человека, и ровно потому, что хранит он другое по природе: `1c-connect.toml` — то, что человек завёл руками (пути, пароли), а здесь лежат решения о достижимости, которые программа запоминает сама. Смешать их значило бы, что чистка доступов рискует задеть пароль базы, а бэкап параметров увозит чужие отпечатки.
const FILE: &str = "access.toml";

/// Номер информационной базы — то, чем ребро называет свой ближний конец.
///
/// **Номер, а не имя** (тот же довод, что у `cfg::CardId`): имя человек правит когда хочет, и книга, ключёванная именем, осиротляла бы все рёбра базы при первом же переименовании. Номер человек не правит — везти за ним нечего.
///
/// Отдельный тип, а не голый `u32`, нужен из-за `Edge::Theirs`: там номер живёт в ЧУЖОМ пространстве имён (номер у владельца), и перепутать его с моим — ровно тот разряд дефектов, который компилятор обязан ловить вместо нас. Различить их до конца тип не может (оба `BaseId`), но спутать номер со счётом или с порядковым номером записи — уже нет.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BaseId(pub u32);

/// Одно умение — то, что агент делает с базой, и то, что дверь разрешает или не разрешает поштучно.
///
/// **Перечисление исчерпывающее, и это закон задачи:** забытое умение обязано не собраться, а не промолчать «не разрешено». Состав взят из замысла (раздел 13, история «Изменить права доступа»): на экране это «Чтение данных», «Запись данных», «Чтение конфигурации», «Выгрузка и загрузка конфигурации», «Обмен файлами проекта».
///
/// **Запись — ЧЛЕН набора, а не второй рычаг рядом с ним.** Прежде у неё был свой потолок (`cfg::Connection::write`, `read_only` у дочернего моста), и из-за этого «инструменты разработчика при только чтении» приходилось охранять проверкой. Членом набора такое сочетание просто невыразимо (замысел, раздел 5), и охранять нечего.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ability {
    /// Чтение данных базы.
    ReadData,
    /// Запись данных в базу.
    WriteData,
    /// Чтение конфигурации базы.
    ReadConfiguration,
    /// Выгрузка и загрузка конфигурации.
    DumpConfiguration,
    /// Обмен файлами каталога проекта.
    ProjectFiles,
}

/// Набор умений — права доступа одной записи.
///
/// **Это ПСЕВДОНИМ готового множества, а не свой тип.** Своему типу пришлось бы заводить `has`, `iter`, `len`, пересечение — то есть переписывать `BTreeSet` словами похуже. Пересечение (самоограничение держателя, замысел, п. 12.3) считается готовым `intersection`, а упорядоченность даёт файлу, который пишется дважды подряд, одни и те же строки — без неё каждая запись переставляла бы права доступа местами и выглядела изменением там, где ничего не менялось.
pub type Abilities = BTreeSet<Ability>;

/// Информационная база на этом компьютере: поля запуска и каталог проекта.
///
/// **Чужой базы как записи не бывает вовсе** (мантра замысла). Она существует только дальним концом ребра — отпечаток владельца плюс его номер базы, — и потому здесь нет ни флага «база здесь», ни рода записи: все базы, которые тут лежат, мои. Из этого же следует, что у `Base` нет ни прав доступа, ни держателей: кому что можно — вопрос ребра, и двум сторонам одной базы можно разное.
///
/// **Ни `Debug`, ни `Serialize` производными здесь не бывает, и это не вкус.** `db_password` держится в памяти открытым (им запускают 1С), поэтому производный `Debug` увёз бы его в журнал, в отказ и в панику — журнал коннектора прикладывают к обращению в поддержку, и одной отладочной строки хватило бы, чтобы обнулить всю работу по шифрованию. Производный `Serialize` увёз бы его открытым в файл. Печать написана рукой (ниже), а на диск база едет отдельной записью (`BaseRow`), чей пароль нельзя получить иначе как через `secrets::Store::seal`. Тот же приём и тот же довод уже стоят у `cfg::Connection`.
#[derive(Clone, PartialEq, Eq)]
pub struct Base {
    pub id: BaseId,
    pub name: String,
    /// Каталог информационной базы (словарь: не «путь к базе»).
    pub path: String,
    pub db_user: String,
    /// Пароль пользователя базы — В ПАМЯТИ открытый, на диске запечатанный. Не открылся — пустая строка, а база названа в `AccessBook::undecryptable`.
    pub db_password: String,
    /// Публикация на веб-сервере — тем же словарём значений, что и прежде (`auto` / `webserver`).
    pub publication: String,
    pub platform: String,
    pub configuration: String,
    /// Каталог проекта — выгрузка конфигурации, с которой работают агенты.
    pub project: String,
}

impl std::fmt::Debug for Base {
    /// Рукописная печать ровно ради одного поля — пароля. Остальные поля печатаются как есть: отладка, которая не называет ни имени базы, ни каталога, слепа и бесполезна, а секрет здесь один.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Base")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("path", &self.path)
            .field("db_user", &self.db_user)
            .field("db_password", &"<скрыт>")
            .field("publication", &self.publication)
            .field("platform", &self.platform)
            .field("configuration", &self.configuration)
            .field("project", &self.project)
            .finish()
    }
}

/// Состояние права стороны — рычаг ВЛАДЕЛЬЦА: пускаю ли я сейчас.
///
/// **Набор лежит ВНУТРИ состояния, а не рядом с ним.** Это прямое требование «одной меры на один вопрос»: держи мы права доступа полем ребра И внутри состояния — у одного факта стало бы два носителя, и расходились бы они молча, при первом же «приостановить». Приостановка не теряет набор именно потому, что несёт его с собой: возобновление возвращает ровно то, что было выдано, и раздавать права заново не нужно.
///
/// **Почему состояние, а не флаг** (замысел, раздел 7): при приостановке не меняется ни одно поле — держатель тот же, набор тот же. Проверка пройдена: нет поля, которое при одном значении становится бессмысленным.
///
/// Состояние есть только у `Holder::Party`. У `Holder::Me` его нет нарочно: там оба конца — я, и приостановленное собственное ребро «в работе» значило бы «агенты видят базу и получают отказ». Обратимое «не сейчас» для своих баз — это второй рычаг, «подключена» (`Working`), и на одной строке эти два не стоят никогда.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Right {
    /// Доступ действует: умение разрешено, если оно в наборе.
    Acts(Abilities),
    /// Доступ приостановлен владельцем. Набор сохранён — возобновление вернёт его целиком.
    Paused(Abilities),
}

impl Right {
    /// Права доступа, которые несёт состояние, — чтобы читатель не повторял матч из двух ветвей на каждом месте, где нужен набор.
    pub fn abilities(&self) -> &Abilities {
        match self {
            Right::Acts(a) => a,
            Right::Paused(a) => a,
        }
    }
}

/// Дальний конец моего ребра — одна ось вместо трёх булевых (`mode` × `role` × `base_here`).
///
/// **Права доступа стоят ПО ВАРИАНТАМ, а не общим полем ребра.** У `Me` и `Awaited` набор лежит прямо здесь, у `Party` — внутри состояния права (`Right`), потому что состояние есть только у стороны. Общее поле `allowed` рядом с `Right` было бы вторым носителем одного факта для стороны — тем самым дефектом, который этот план и сносит; поля же, которое при одном значении становится бессмысленным, здесь нет ни одного.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// Агенты этого компьютера. Кода себе не выдают: доверие себе не выдаётся, оно ставится щелчком.
    Me {
        /// Права доступа, с которыми мои агенты ходят в мою базу.
        allowed: Abilities,
    },
    /// Другой компьютер с ключом — и рабочее место, и агентский клиент.
    Party {
        /// Отпечаток — ЕДИНСТВЕННОЕ проверенное тождество стороны.
        key: EndpointId,
        /// Самоназвание компьютера. Непроверенное, и на экране стоит в кавычках именно поэтому.
        says_name: String,
        /// Рычаг владельца и права доступа одной вещью — см. `Right`.
        right: Right,
    },
    /// Выданный код доступа — недородившееся ребро. Ввод кода вписывает держателя, и кода после этого не существует; отдельного хранилища кодов не бывает (замысел, раздел 3, «Код — не вещь»).
    Awaited {
        /// Отпечаток кода, а не сам код: по отпечатку код обратно не собрать, и укравший файл не получит доступа. Тот же приём и тот же довод, что у `enrolled::IssuedTicket`.
        code_hash: [u8; 32],
        /// Срок действия. Истёкшие коды до памяти не доживают — их выбрасывает чтение книги (`AccessBook::open`).
        good_until: SystemTime,
        /// Права доступа, которые получит тот, кто введёт код.
        allowed: Abilities,
    },
}

/// Ребро: кто до какой базы дотягивается и что ему при этом можно.
///
/// Три случая живут одной формой и без единой ветки «здесь так, а там иначе»: мои агенты в моей базе, чужой агент в моей базе, я в чужой базе.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edge {
    /// Моя база — ближний конец мой, дальний назван держателем.
    Mine { base: BaseId, holder: Holder },
    /// Чужая база — ближний конец чужой. Ни каталога, ни пароля тут нет: править чужую базу невыразимо, а не запрещено.
    Theirs {
        /// Отпечаток владельца базы.
        owner: EndpointId,
        /// Номер базы У ВЛАДЕЛЬЦА — в моё пространство имён он не переводится.
        their_base: BaseId,
        /// Как владелец назвал свою базу. Строка чужая, потому и `says_`.
        says_base: String,
        /// ПАМЯТКА о выданном мне. Правду о нём знает дверь владельца; расходиться они могут, и спор решается её ответом, а не этим полем.
        allowed: Abilities,
        /// Самоограничение держателя (замысел, п. 12.3): чем я САМ согласился пользоваться. Расширить себе разрешённое оно не может — действует пересечение, и считает его дверь владельца.
        used: Abilities,
        /// Каталог проекта МОЕЙ копии. Он есть ровно там, где есть мой диск, и потому стоит на этом конце.
        project: String,
    },
}

impl Edge {
    /// Ключ пары «база — держатель». Книга ключуется им, а не ищет перебором: два ребра на одну пару невыразимы, если ключ есть, и неизбежны, если его нет.
    fn key(&self) -> EdgeKey {
        match self {
            Edge::Mine { base, holder } => match holder {
                Holder::Me { .. } => EdgeKey::Mine(*base, Identity::Me),
                Holder::Party { key, .. } => EdgeKey::Mine(*base, Identity::Key(*key)),
                Holder::Awaited { code_hash, .. } => EdgeKey::Code(*base, *code_hash),
            },
            Edge::Theirs { owner, their_base, .. } => EdgeKey::Theirs(*owner, *their_base),
        }
    }

    /// Как назвать это место человеку, который пошёл править файл руками. Нужно отказу чтения: без имени места он читает файл целиком и гадает.
    fn place_words(&self) -> String {
        match self {
            Edge::Mine { base, holder } => match holder {
                Holder::Me { .. } => format!("доступ к информационной базе №{} для агентов этого компьютера", base.0),
                Holder::Party { key, says_name, .. } => {
                    format!("доступ к информационной базе №{} для компьютера «{says_name}» (отпечаток {})", base.0, short(key))
                }
                Holder::Awaited { code_hash, .. } => {
                    format!(
                        "код доступа к информационной базе №{} (отпечаток {})",
                        base.0,
                        crate::enroll::short_key(&hex::encode(code_hash))
                    )
                }
            },
            Edge::Theirs { owner, their_base, says_base, .. } => {
                format!("доступ к базе «{says_base}» №{} на компьютере с отпечатком {}", their_base.0, short(owner))
            }
        }
    }
}

/// Отпечаток короткими знаками — одним приёмом со всей программой (`enroll::short_key`): 64 знака сплошной строкой ни журнал, ни отказ не носят, а сверяют отпечаток по коротким знакам голосом.
fn short(key: &EndpointId) -> String {
    crate::enroll::short_key(&key.to_string())
}

/// Ключ книги. Приватный нарочно: наружу отдаются рёбра, а по чему они разложены — дело книги.
///
/// Вариантов три, потому что держателей, которых можно СПРОСИТЬ, два, а код держателем ещё не стал: `Code` ключуется отпечатком кода, и попасть в него запросом «можно ли» нельзя в принципе — тождества у кода нет.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum EdgeKey {
    Mine(BaseId, Identity),
    Code(BaseId, [u8; 32]),
    Theirs(EndpointId, BaseId),
}

/// Чьё тождество спрашивают у двери.
///
/// Двое, а не трое: `Me` — агенты этого компьютера, `Key` — всякий, кто предъявил ключ. Агентский клиент своего варианта не получает нарочно — он такой же компьютер с ключом, и различать его здесь значило бы заводить ось, которая ничего не решает.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Identity {
    Me,
    Key(EndpointId),
}

/// Приговор двери — что сказать спросившему.
///
/// Четыре исхода, и три из них разные СЛОВА, а не одно «нельзя»: сегодняшний проект смешивал их, оттого отказ объяснялся то законом, то молчанием. `Paused` отделён от `NoAccess` потому, что та сторона вправе узнать правду (замысел, раздел 7): скрой приостановку — и человек пойдёт чинить сеть, а кончит входом по новому коду. `NotAllowed` называет УМЕНИЕ: «не разрешено» без имени права не говорит человеку, о чём просить владельца.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    NoAccess,
    Paused,
    NotAllowed(Ability),
}

/// К какой базе подключены агенты — рычаг ДЕРЖАТЕЛЯ: ходят ли мои агенты сейчас.
///
/// Одна ссылка на уровне книги, а не признак на каждой строке. Признаком она была бы вторым носителем ограничения «подключена одна»: строк с признаком могло бы оказаться две, и какая из них правда — не ответил бы никто.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Working {
    None,
    Mine(BaseId),
    Theirs(EndpointId, BaseId),
}

/// Книга рёбер — единственный ответчик на вопрос «можно ли».
#[derive(Debug)]
pub struct AccessBook {
    path: PathBuf,
    bases: Vec<Base>,
    edges: Vec<Edge>,
    /// Указатель в `edges` по ключу пары. Это НЕ второй носитель: рёбра лежат в `edges`, здесь только их места, и строится указатель ровно один раз, из самих рёбер (`Edge::key`). Без него `can` искал бы перебором, а два ребра на одну пару прошли бы чтение молча.
    index: HashMap<EdgeKey, usize>,
    working: Working,
    /// Базы, чей пароль не распечатался. Список, а не молчание: человек обязан узнать, почему 1С не запускается, а книга из-за пароля не падает (`BaseRow::into_base`).
    undecryptable: Vec<BaseId>,
}

impl AccessBook {
    /// Читает книгу из каталога состояния. Файла нет — книга пуста: это первый запуск, а не беда.
    ///
    /// **Непрочитанный файл — отказ, а не пустая книга.** Книга зачислений в таком случае откладывает файл в сторону и живёт дальше (`enrolled::load_raw`), и там это законно: зачисления восстановимы, человек подключается кодом ещё раз. Здесь не так — пустая книга значит «доступа нет ни у кого», то есть молчаливый отзыв всех доступов разом, включая доступ собственных агентов. Цена отказа — программа скажет, какой файл и чем плох; цена молчания — человек раздаёт коды заново, не понимая, за что.
    ///
    /// **Номер базы, которого нет, при чтении НЕ отвергается.** База могла уйти законно — человек удалил её из списка, — и ронять из-за такой строки весь файл значило бы наказывать за обычное дело. Ловит её `can`, приговором «нет доступа».
    ///
    /// **Истёкшие коды выбрасываются здесь же.** Срок формой не выражается (замысел, раздел 5), и сказателем назначено чтение: в памяти истёкших кодов не бывает. На диск при этом ничего не пишется — чтение книги не правит файл человека; строку снимет первая же запись.
    ///
    /// **Миграций нет.** Старые ключи отвергаются с называнием новых: `deny_unknown_fields` на обеих записях рисует в отказе и неизвестное имя, и список тех, что здесь ждут. В проде никого, живой файл один — владельца.
    pub fn open(state_dir: &Path, store: &crate::secrets::Store) -> Result<AccessBook, String> {
        let path = state_dir.join(FILE);
        let file = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<BookFile>(&text).map_err(|e| parse_refusal(&path, &text, &e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BookFile::default(),
            Err(e) => return Err(format!("файл доступа {} не прочитан: {e}", path.display())),
        };

        let mut undecryptable = Vec::new();
        let bases: Vec<Base> = file.base.into_iter().map(|row| row.into_base(store, &mut undecryptable)).collect();

        let now = SystemTime::now();
        let mut edges: Vec<Edge> = Vec::with_capacity(file.edge.len());
        for (no, row) in file.edge.into_iter().enumerate() {
            let edge = row.into_edge(no + 1)?;
            if let Edge::Mine { holder: Holder::Awaited { good_until, .. }, .. } = &edge {
                if *good_until <= now {
                    continue;
                }
            }
            edges.push(edge);
        }

        let mut index: HashMap<EdgeKey, usize> = HashMap::with_capacity(edges.len());
        for (at, edge) in edges.iter().enumerate() {
            if let Some(first) = index.insert(edge.key(), at) {
                return Err(format!(
                    "в файле доступа {} дважды описан {}: записи доступа {} и {}. Оставьте одну — права доступа у этих записей могут быть разными, и выбрать за вас мы не вправе.",
                    path.display(),
                    edge.place_words(),
                    first + 1,
                    at + 1
                ));
            }
        }

        Ok(AccessBook { path, bases, edges, index, working: file.working.into(), undecryptable })
    }

    /// Информационные базы, чей пароль не распечатался этим хранилищем. Пусто — всё открылось.
    pub fn undecryptable(&self) -> &[BaseId] {
        &self.undecryptable
    }

    /// Информационные базы этого компьютера — в том порядке, в каком они лежат в файле.
    pub fn bases(&self) -> &[Base] {
        &self.bases
    }

    /// Все рёбра книги, включая недородившиеся (выданные коды) и чужие базы.
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// К какой базе подключены агенты.
    pub fn working(&self) -> Working {
        self.working
    }

    /// Файл, из которого книга прочитана, — чтобы тот, кто её меняет, не собирал путь вторым местом.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// **Можно ли.** Единственный ответчик: три факта на входе, три ветви, никакой таблицы N×M.
    ///
    /// Зовётся на КАЖДЫЙ вызов, для своих агентов тоже (держатель `Me`). Следствие принято осознанно (замысел, п. 12.1): дочерний `mcp-1c` идёт одним на базу в полную силу и о правах не знает — при разных наборах у разных держателей фильтровать можно только по вызову, то есть здесь. Вся защита в двери; ребёнок доверенный, и второй меры (`read_only` у ребёнка) не будет.
    ///
    /// **Поиска по списку нет** — ключ пары. И отвечает функция только про МОИ базы: для чужой базы «можно ли» считает дверь владельца, а мой мост лишь предлагает агентам набор из памятки.
    ///
    /// Проверка номера базы идёт перебором по `bases`, и это сознательная мелочь: баз на компьютере единицы, а свой указатель по ним был бы вторым носителем состава ради экономии, которой не видно.
    pub fn can(&self, who: &Identity, base: BaseId, what: Ability) -> Verdict {
        if !self.bases.iter().any(|b| b.id == base) {
            return Verdict::NoAccess;
        }
        let Some(&at) = self.index.get(&EdgeKey::Mine(base, *who)) else {
            return Verdict::NoAccess;
        };
        match &self.edges[at] {
            Edge::Mine { holder, .. } => match holder {
                Holder::Me { allowed } => in_set(allowed, what),
                Holder::Party { right, .. } => match right {
                    Right::Paused(_) => Verdict::Paused,
                    Right::Acts(allowed) => in_set(allowed, what),
                },
                // Недостижимо по устройству ключа: код ключуется `EdgeKey::Code`, и запросом о тождестве в него не попасть.
                // Ветвь стоит здесь не для порядка, а потому что `_` в этом модуле запрещён: заведи кто-то четвёртого держателя — пусть не соберётся.
                Holder::Awaited { .. } => Verdict::NoAccess,
            },
            // Тоже недостижимо: чужие базы ключуются `EdgeKey::Theirs`. Довод тот же.
            Edge::Theirs { .. } => Verdict::NoAccess,
        }
    }
}

/// Отказ разбора файла СВОИМИ словами: что не так и в какой строке — без отрывка самой строки.
///
/// **`Display` ошибки `toml` сюда не идёт.** Он рисует отрывок исходного файла с подчёркиванием, и при ошибке типа в строке пароля пароль уехал бы в сообщение, а сообщения коннектора идут в журнал и в обращение в поддержку. Номер строки человеку достаточен: файл у него перед глазами, а мы его содержимого не повторяем.
///
/// Номер считается по переводам строк до начала отрезка — `toml` даёт отрезок байтами, а человек считает строками. Отрезка нет (бывает у ошибок, не привязанных к месту) — говорим без номера, но не молчим и не выдумываем «строка 0».
fn parse_refusal(path: &Path, text: &str, e: &toml::de::Error) -> String {
    let head = format!("файл доступа {} не прочитан", path.display());
    match e.span() {
        Some(at) => {
            let line = text.get(..at.start).map_or(1, |before| before.matches('\n').count() + 1);
            format!("{head}, строка {line}: {}", e.message())
        }
        None => format!("{head}: {}", e.message()),
    }
}

/// Последняя ветвь «можно ли»: умение в наборе или нет. Отдельной функцией — чтобы два держателя, у которых набор лежит в разных местах, отвечали ОДНИМ кодом, а не двумя похожими.
fn in_set(allowed: &Abilities, what: Ability) -> Verdict {
    if allowed.contains(&what) {
        Verdict::Yes
    } else {
        Verdict::NotAllowed(what)
    }
}

/// Файл целиком: базы, рёбра и ссылка «подключена» столбцом в том же файле.
///
/// Ссылка лежит ЗДЕСЬ, а не отдельным файлом, потому что она о рёбрах этой же книги: удаление ребра обязано чистить ссылку одной правкой, а не согласовывать два файла, которые могут разойтись при любом сбое записи.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BookFile {
    #[serde(default)]
    working: Option<WorkingRow>,
    #[serde(default)]
    base: Vec<BaseRow>,
    #[serde(default)]
    edge: Vec<EdgeRow>,
}

/// Запечатанное значение — пароль, каким он лежит на диске.
///
/// **Открытого текста внутрь не попадает ни одной дорогой.** Поле приватное, конструктора из строки нет, а из `serde` сюда приходит только то, что уже записано в файле. Единственный способ ЗАВЕСТИ такое значение — `secrets::Store::seal`; появится он тогда же, когда появится писатель книги (задача 2), и другого пути ему не оставлено нарочно: именно так открытый пароль однажды и оказывался в файле — не злым умыслом, а тем, что поле было обычной строкой.
#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
struct Sealed(String);

/// Единственные слова отказа для этого поля — ПОСТОЯННЫЕ, без значения из файла.
///
/// **Чем куплено (круг починки 2, находка ревью безопасности).** Отрывок исходной строки из отказа убрали (`parse_refusal`), а значение пришло вторым путём: сообщение `serde` об ошибке типа несёт его само — «invalid type: integer `12345678`, expected a string». Пароль из одних цифр человек запишет без кавычек не нарочно, а потому что toml это позволяет, — и отказ с его паролем уедет на экран и в журнал.
///
/// Чинить осмотром каждого сообщения нельзя: сообщений у `serde` много, и следующее напишут не здесь. Поэтому путь закрыт УСТРОЙСТВОМ — своим посетителем (ниже), который на всякий нестроковый вид значения отвечает этой строкой. Сообщения `serde` про это поле после этого не бывает вовсе.
const A_PASSWORD_MUST_BE_A_QUOTED_STRING: &str = "db_password обязан быть строкой в кавычках";

impl<'de> Deserialize<'de> for Sealed {
    /// Разбор идёт через `deserialize_any`, а не `deserialize_str`, и это существенно: попроси мы у `toml` сразу строку — об ошибке типа сказал бы ОН, своими словами и со значением внутри, и посетитель до этого не дожил бы. С `deserialize_any` всякое прочитанное значение приходит сюда, и отвечаем на него мы.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Sealed, D::Error> {
        d.deserialize_any(SealedVisitor)
    }
}

/// Посетитель запечатанного значения: строку берёт, на всё остальное отвечает одним и тем же текстом.
///
/// Отвергнуты ВСЕ нестроковые виды поимённо, а не только те, чьё умолчание `serde` печатает со значением. Разбирать, какое из умолчаний значение несёт, а какое нет, — это осмотр, который переживёт ровно до следующей версии `serde`; здесь правило одно на все виды, и проверять в нём нечего.
struct SealedVisitor;

impl<'de> serde::de::Visitor<'de> for SealedVisitor {
    type Value = Sealed;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(A_PASSWORD_MUST_BE_A_QUOTED_STRING)
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Sealed, E> {
        Ok(Sealed(v.to_string()))
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_i128<E: serde::de::Error>(self, _: i128) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_u128<E: serde::de::Error>(self, _: u128) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_char<E: serde::de::Error>(self, _: char) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_bytes<E: serde::de::Error>(self, _: &[u8]) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Sealed, E> {
        Err(E::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, _: A) -> Result<Sealed, A::Error> {
        Err(serde::de::Error::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, _: A) -> Result<Sealed, A::Error> {
        Err(serde::de::Error::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }

    fn visit_enum<A: serde::de::EnumAccess<'de>>(self, _: A) -> Result<Sealed, A::Error> {
        Err(serde::de::Error::custom(A_PASSWORD_MUST_BE_A_QUOTED_STRING))
    }
}

impl Sealed {
    /// Распечатывает пароль хранилищем. `field` — имя поля, то же, что было у `seal`: без него шифртексты двух полей одного файла взаимозаменяемы (см. `secrets::Store::seal`).
    ///
    /// Значение без префикса `secrets::PREFIX` возвращается как есть — так устроен `Store::open`, и это сознательно: владелец, заполнивший `access.toml` руками, пишет пароль открытым, и первая же запись книги его запечатает. Миграцией это не является — старых файлов у этой книги не бывает вовсе.
    fn open(&self, store: &crate::secrets::Store) -> Result<String, crate::secrets::OpenError> {
        store.open("db_password", &self.0)
    }
}

/// Информационная база на диске: то же, что `Base`, но с запечатанным паролем.
///
/// Отдельная запись нужна ровно затем, чтобы тип пароля на диске отличался от типа пароля в памяти: пока это была одна и та же `String`, ничто не мешало записать открытый текст, и ничто об этом не говорило.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaseRow {
    id: BaseId,
    name: String,
    path: String,
    /// Поля ниже помечены умолчанием не ради послабления, а потому что база, заведённая без них, РАБОТАЕТ: пользователь и пароль нужны не всякой базе, публикация поднимается сама, версия платформы выбирается лестницей, каталог проекта нужен только обмену файлами. Отказ на их отсутствие остановил бы чтение там, где дело идёт.
    #[serde(default)]
    db_user: String,
    #[serde(default)]
    db_password: Option<Sealed>,
    #[serde(default)]
    publication: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    configuration: String,
    #[serde(default)]
    project: String,
}

impl BaseRow {
    /// Превращает запись файла в базу, распечатывая пароль. Не открылся — пароль пуст, а номер базы уходит в `bad`.
    ///
    /// **Неоткрытый пароль не роняет книгу.** Пароль нужен запуску 1С, а не ответу «можно ли», и уронить из-за него ВСЕ доступы разом было бы наказанием не по вине. Промолчать тоже нельзя — человек увидел бы базу, которая не запускается, и не узнал бы почему. `Foreign` и `Broken` здесь не различаются по тому же доводу, что в `cfg::open_or_mark`: снаружи обе причины читаются одинаково — «пароль не открылся, введите заново».
    fn into_base(self, store: &crate::secrets::Store, bad: &mut Vec<BaseId>) -> Base {
        let db_password = match self.db_password {
            None => String::new(),
            Some(sealed) => sealed.open(store).unwrap_or_else(|_| {
                bad.push(self.id);
                String::new()
            }),
        };
        Base {
            id: self.id,
            name: self.name,
            path: self.path,
            db_user: self.db_user,
            db_password,
            publication: self.publication,
            platform: self.platform,
            configuration: self.configuration,
            project: self.project,
        }
    }
}

/// Ссылка «подключена» на диске: номер базы и, если база чужая, отпечаток её владельца.
///
/// Три состояния одной строкой, а не тремя ключами: раздела нет — агенты не подключены; отпечатка нет — база своя. Отдельный ключ «подключена ли» был бы вторым носителем того же факта и мог бы противоречить номеру.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkingRow {
    base: BaseId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<EndpointId>,
}

impl From<Option<WorkingRow>> for Working {
    fn from(row: Option<WorkingRow>) -> Working {
        match row {
            None => Working::None,
            Some(WorkingRow { base, owner: None }) => Working::Mine(base),
            Some(WorkingRow { base, owner: Some(owner) }) => Working::Theirs(owner, base),
        }
    }
}

/// Состояние права на диске — словом, а не признаком `paused = true`.
///
/// Словарь экрана говорит «действует / приостановлен», и файл говорит тем же: признак пришлось бы читать наоборот («не приостановлен» значит «действует»), а человек, открывший файл руками, читает слово.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RightWord {
    Acts,
    Paused,
}

/// Одно ребро на диске — плоской строкой с держателем в первом ключе.
///
/// **Почему не та же структура, что в памяти.** Вложенные варианты `serde` раскладывает в toml подтаблицами (`[edge.mine.holder.party]`), и файл, который человек открывает руками, становится нечитаемым, а порядок «значения до таблиц» в массиве таблиц — ловушкой при записи. Здесь форма плоская и читаемая, а разбор в настоящие варианты делает `into_edge` — один раз и в одном месте.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "holder", rename_all = "snake_case", deny_unknown_fields)]
enum EdgeRow {
    Me {
        base: BaseId,
        allowed: Abilities,
    },
    Party {
        base: BaseId,
        key: EndpointId,
        says_name: String,
        right: RightWord,
        allowed: Abilities,
    },
    Awaited {
        base: BaseId,
        /// Отпечаток кода шестнадцатеричной строкой: `[u8; 32]` уехал бы в toml массивом из 32 чисел, который человеку нечитаем, а глазом с выданным кодом не сверить.
        code_hash: String,
        /// Срок — секундами от начала эпохи. `SystemTime` своего представления в toml не имеет, а местная дата в файле состояния спорила бы сама с собой при переводе часов.
        good_until: u64,
        allowed: Abilities,
    },
    Owner {
        owner: EndpointId,
        their_base: BaseId,
        says_base: String,
        allowed: Abilities,
        used: Abilities,
        project: String,
    },
}

impl EdgeRow {
    /// Превращает строку файла в ребро. Номер записи нужен отказу: человек пойдёт править файл руками, и без номера он ищет строку глазами.
    fn into_edge(self, no: usize) -> Result<Edge, String> {
        Ok(match self {
            EdgeRow::Me { base, allowed } => Edge::Mine { base, holder: Holder::Me { allowed } },
            EdgeRow::Party { base, key, says_name, right, allowed } => {
                let right = match right {
                    RightWord::Acts => Right::Acts(allowed),
                    RightWord::Paused => Right::Paused(allowed),
                };
                Edge::Mine { base, holder: Holder::Party { key, says_name, right } }
            }
            EdgeRow::Awaited { base, code_hash, good_until, allowed } => {
                let bytes = hex::decode(&code_hash).map_err(|e| format!("запись доступа {no}: отпечаток кода не разобран ({e})"))?;
                let code_hash: [u8; 32] =
                    bytes.try_into().map_err(|_| format!("запись доступа {no}: отпечаток кода обязан быть длиной 32 байта (64 знака)"))?;
                Edge::Mine {
                    base,
                    holder: Holder::Awaited { code_hash, good_until: UNIX_EPOCH + Duration::from_secs(good_until), allowed },
                }
            }
            EdgeRow::Owner { owner, their_base, says_base, allowed, used, project } => {
                Edge::Theirs { owner, their_base, says_base, allowed, used, project }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Свой каталог состояния на каждую пробу: книга живёт файлом, и две пробы в одном каталоге читали бы чужую запись, а падали бы по очереди и необъяснимо.
    fn stand(name: &str, body: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("onec-access-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("access.toml"), body).unwrap();
        d
    }

    /// Ключ из семени, а не случайный: книге нужен чей-то отпечаток, а какой именно — этим пробам безразлично.
    fn a_key(n: u8) -> iroh::EndpointId {
        iroh::SecretKey::from_bytes(&[n; 32]).public()
    }

    /// Срок, который наверняка ещё не вышел, — чтобы проба про форму кода не падала от хода часов.
    fn long_from_now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600
    }

    /// Ребро указывает на номер базы, которого в книге нет, — и это ловит `может`, а не чтение.
    ///
    /// Чем опасен случай: база могла уйти законно (человек удалил её из списка), и отвергнуть за это весь файл значило бы уронить программу из-за записи, которая никому ничего не даёт. Молча считать такое ребро живым — ровно наоборот: агент получил бы «да» на базу, которой нет, и упёрся бы в отказ уже внутри, без слов. Поэтому файл читается, а приговор — «нет доступа».
    #[test]
    fn an_edge_with_no_base_is_no_access() {
        let dir = stand(
            "no-base",
            r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'

[[edge]]
holder = "me"
base = 7
allowed = ["read_data"]
"#,
        );
        let book =
            AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect("номер базы, которого нет, отвергать при чтении нельзя");
        assert_eq!(book.edges().len(), 1, "ребро обязано остаться в книге: его судьбу решает «может», а не чтение");
        assert_eq!(book.can(&Identity::Me, BaseId(7), Ability::ReadData), Verdict::NoAccess);
    }

    /// Два ребра на одну пару «база — держатель» отвергаются при чтении, и отказ НАЗЫВАЕТ оба места.
    ///
    /// Чем опасен случай: книга ключуется парой, и выбрать за человека, какая из двух строк настоящая, мы не вправе — у них разные права доступа. Промолчи мы (возьми последнюю), и файл на диске говорил бы одно, а дверь отвечала бы другое. Названы оба места именно затем, чтобы человек нашёл их руками: без номеров записей он читает файл целиком и гадает.
    #[test]
    fn two_edges_on_one_key_are_refused_by_name() {
        let key = a_key(9);
        let dir = stand(
            "twice",
            &format!(
                r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'

[[edge]]
holder = "party"
base = 1
key = "{key}"
says_name = "ноутбук"
right = "acts"
allowed = ["read_data"]

[[edge]]
holder = "party"
base = 1
key = "{key}"
says_name = "ноутбук"
right = "paused"
allowed = ["read_data", "write_data"]
"#
            ),
        );
        let refusal =
            AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect_err("две записи на одну пару обязаны остановить чтение");
        assert!(refusal.contains("записи доступа 1 и 2"), "отказ обязан назвать ОБА места: {refusal}");
        assert!(refusal.contains("ноутбук"), "отказ обязан назвать, о чьём доступе речь: {refusal}");
    }

    /// Код доступа — недородившееся ребро, а не отдельная запись: он лежит в той же книге и до ввода не даёт доступа никому.
    ///
    /// Чем опасен случай: пока у кодов было своё хранилище, «выдан код» и «есть доступ» были двумя мерами одного отношения, и расходились они молча. Здесь мера одна — ребро с держателем `Ожидается`, — и спросить у книги «можно ли» этим кодом нельзя в принципе: держателя у него ещё нет, а ключ пары без держателя не собирается.
    #[test]
    fn a_code_is_an_unborn_edge_not_a_record() {
        let dir = stand(
            "code",
            &format!(
                r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'

[[edge]]
holder = "awaited"
base = 1
code_hash = "{}"
good_until = {}
allowed = ["read_data", "write_data"]
"#,
                "ab".repeat(32),
                long_from_now()
            ),
        );
        let book = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect("ожидающий код — обычная запись книги");
        assert_eq!(book.edges().len(), 1, "отдельного хранилища кодов нет: код лежит ребром");
        assert!(
            matches!(book.edges().first(), Some(Edge::Mine { holder: Holder::Awaited { .. }, .. })),
            "код обязан лежать именно вариантом держателя"
        );
        assert_eq!(book.can(&Identity::Me, BaseId(1), Ability::ReadData), Verdict::NoAccess, "выданный код не даёт доступа мне");
        assert_eq!(book.can(&Identity::Key(a_key(9)), BaseId(1), Ability::ReadData), Verdict::NoAccess, "и никому другому — до ввода");
    }

    /// Истёкший код не доживает до памяти: его выбрасывает чтение книги.
    ///
    /// Чем опасен случай: срок формой не выражается (замысел, раздел 5, «где не вышло»), и сказателем здесь назначено чтение. Оставь мы истёкшую строку в памяти — счёт ожидающих кодов на вкладке врал бы, а ввод просроченного кода отвергался бы где-то дальше и по другому поводу.
    #[test]
    fn an_expired_code_is_gone_by_the_time_the_book_is_read() {
        let dir = stand(
            "stale-code",
            &format!(
                r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'

[[edge]]
holder = "awaited"
base = 1
code_hash = "{}"
good_until = 1
allowed = ["read_data"]
"#,
                "cd".repeat(32)
            ),
        );
        let book = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect("истёкший код — не беда файла");
        assert!(book.edges().is_empty(), "истёкших кодов в памяти не бывает");
    }

    /// Приостановка не трогает набор: `Приостановлено` несёт те же права доступа, что несло `Действует`.
    ///
    /// Чем опасен случай: приостановка обратима, и возобновление обязано вернуть ровно то, что было выдано. Потеряй набор при приостановке — и «возобновить» пришлось бы раздавать права заново, то есть лёгкое деяние стало бы тяжёлым. И приговор здесь именно «приостановлен», а не «не разрешено»: та сторона вправе узнать правду (замысел, раздел 7), иначе она чинит сеть вместо того, чтобы позвонить владельцу.
    #[test]
    fn paused_keeps_the_abilities_it_was_given() {
        let key = a_key(3);
        let dir = stand(
            "paused",
            &format!(
                r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'

[[edge]]
holder = "party"
base = 1
key = "{key}"
says_name = "стажёр"
right = "paused"
allowed = ["read_data", "write_data"]
"#
            ),
        );
        let book = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect("приостановленный доступ — обычная запись книги");
        let Some(Edge::Mine { holder: Holder::Party { right: Right::Paused(allowed), .. }, .. }) = book.edges().first() else {
            panic!("ребро обязано прочитаться приостановленным, с набором внутри");
        };
        assert_eq!(allowed.len(), 2, "набор не теряется приостановкой");
        assert!(allowed.contains(&Ability::WriteData));
        assert_eq!(book.can(&Identity::Key(key), BaseId(1), Ability::ReadData), Verdict::Paused);
        assert_eq!(
            book.can(&Identity::Key(key), BaseId(1), Ability::ProjectFiles),
            Verdict::Paused,
            "приостановка отвечает ПРЕЖДЕ набора: иначе та сторона услышала бы «не разрешено» и пошла бы просить право, которое у неё есть"
        );
    }

    /// Отладочная печать книги пароля не несёт — ни одна, ни вся целиком.
    ///
    /// Чем опасен случай: журнал коннектора прикладывают к обращению в поддержку, и производный `Debug` напечатал бы `db_password` полем как есть — в журнал, в сообщение об отказе, в панику. Вся работа по шифрованию обнулилась бы одной отладочной строкой. Тот же сторож и тот же довод уже стоят у `cfg::Connection` (`debug_output_never_carries_a_password`).
    #[test]
    fn the_debug_output_of_the_book_never_carries_a_password() {
        let dir = stand("debug", "");
        let store = crate::secrets::Store::file(&dir);
        let sealed = store.seal("db_password", "секрет-базы").expect("шифрование в каталоге пробы обязано работать");
        std::fs::write(
            dir.join("access.toml"),
            format!(
                r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'
db_user = "Администратор"
db_password = "{sealed}"
"#
            ),
        )
        .unwrap();
        let book = AccessBook::open(&dir, &store).expect("запечатанный пароль обязан открыться");
        assert_eq!(book.bases()[0].db_password, "секрет-базы", "в памяти пароль открыт — им запускают 1С");
        let text = format!("{book:?}");
        assert!(!text.contains("секрет-базы"), "{text}");
        assert_eq!(text.matches("<скрыт>").count(), 1, "скрыт ровно один пароль — на одну базу");
        assert!(text.contains("Бухгалтерия"), "отладка не должна ослепнуть");
    }

    /// Пароль лежит в файле запечатанным, а не открытым текстом.
    ///
    /// Чем опасен случай: проект от открытых паролей в настройках уже отрезался (`secrets::Store`), и новый файл с открытым `db_password` вернул бы ровно то, что было снято. Проверяется обе стороны разом: открытого пароля в файле нет, а в памяти он есть — иначе «запечатано» значило бы «потеряно».
    #[test]
    fn a_password_lies_sealed_in_the_file_and_open_only_in_memory() {
        let dir = stand("sealed", "");
        let store = crate::secrets::Store::file(&dir);
        let sealed = store.seal("db_password", "секрет-базы").unwrap();
        let body = format!(
            r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'
db_password = "{sealed}"
"#
        );
        assert!(!body.contains("секрет-базы"), "шифртекст не содержит пароля — это и есть смысл запечатывания");
        std::fs::write(dir.join("access.toml"), &body).unwrap();
        let book = AccessBook::open(&dir, &store).expect("запечатанный пароль обязан открыться");
        assert_eq!(book.bases()[0].db_password, "секрет-базы");
        assert!(book.undecryptable().is_empty(), "свой же шифртекст обязан открыться своим же хранилищем");
    }

    /// Непрочитанный шифртекст не роняет книгу и не молчит: пароль пуст, а база названа.
    ///
    /// Чем опасен случай: пароль нужен запуску 1С, а не ответу «можно ли», — ронять из-за него ВСЕ доступы разом было бы наказанием не по вине. Промолчать тоже нельзя: человек увидел бы базу, которая не запускается, и не узнал бы почему. Тот же разбор и тот же довод, что у `cfg::open_or_mark`: `Foreign` и `Broken` здесь не различаются, снаружи обе читаются как «пароль не открылся, введите заново».
    #[test]
    fn a_password_that_does_not_open_leaves_the_base_named_not_the_book_dead() {
        let dir = stand(
            "foreign",
            r#"
[[base]]
id = 4
name = "Бухгалтерия"
path = 'C:\Bases\Buh'
db_password = "enc1:00112233445566778899aabbccddeeff"
"#,
        );
        let book = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect("чужой шифртекст — не беда всей книги");
        assert_eq!(book.bases()[0].db_password, "", "неоткрытый пароль в память не попадает даже шифртекстом");
        assert_eq!(book.undecryptable(), [BaseId(4)], "и база названа — иначе человек не узнает, почему 1С не запускается");
    }

    /// Отказ разбора файла говорит, ЧТО не так и в какой строке, но самой строки не повторяет.
    ///
    /// Чем опасен случай: `Display` ошибки `toml` рисует отрывок исходного файла с подчёркиванием — то есть при ошибке типа в строке пароля в сообщение уехал бы пароль, а сообщения коннектора идут в журнал и в поддержку. Номер строки человеку достаточен: файл у него перед глазами.
    #[test]
    fn a_refusal_of_a_broken_file_names_the_line_without_echoing_it() {
        let dir = stand(
            "broken",
            r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'
db_password = ["секрет-базы"]
"#,
        );
        let refusal = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect_err("массив вместо строки — беда файла");
        assert!(!refusal.contains("секрет-базы"), "отрывок исходной строки в отказ не уходит: {refusal}");
        assert!(refusal.contains("строка 6"), "но строку отказ называет — иначе человек ищет беду глазами: {refusal}");
    }

    /// Пароль, записанный числом, отвергается — и само число в отказ не уходит.
    ///
    /// Чем опасен случай: отрывок исходной строки из отказа убран, но значение приходило ВТОРЫМ путём — сообщением `serde` об ошибке типа, которое несёт его само («invalid type: integer `12345678`»). Пароль из одних цифр человек запишет без кавычек не нарочно, а потому что toml это позволяет, — и отказ с его паролем попадёт на экран и в журнал. Закрыто устройством: у `Sealed` свой посетитель, и на любое нестроковое значение он отвечает постоянным текстом, так что сообщения `serde` про это поле просто не бывает.
    #[test]
    fn a_password_written_as_a_number_is_refused_without_echoing_it() {
        let dir = stand(
            "number-password",
            r#"
[[base]]
id = 1
name = "Бухгалтерия"
path = 'C:\Bases\Buh'
db_password = 12345678
"#,
        );
        let refusal = AccessBook::open(&dir, &crate::secrets::Store::file(&dir)).expect_err("пароль без кавычек — беда файла");
        assert!(!refusal.contains("12345678"), "значение из файла в отказ не уходит ни одним путём: {refusal}");
        assert!(refusal.contains("db_password"), "но поле отказ называет — иначе человеку нечего искать: {refusal}");
    }
}
