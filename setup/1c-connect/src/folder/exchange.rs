//! Обмен папкой: правила того, что происходит на диске и чего не происходит вовсе.
//!
//! Решение, что делать с каждым файлом, принимает `plan::decide` — тут то, что остаётся после него: потолок записи (кто кому вправе
//! класть файлы), разные профили у пары, укладка проигравшего и числа для журнала. Провод — в `sync` ниже, и он тонкий нарочно: всё,
//! что можно проверить без двух машин, проверяется без них.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`, задача 6 плана `2026-12-07-folder-sync.md`.

use super::plan::{Act, Why};
use super::Listing;
use crate::cfg::CardId;
use crate::wire::Ceiling;
use common::kit::Kit;
use std::path::{Path, PathBuf};

/// Подпапка, куда ложится проигравший во встречной правке.
///
/// **Имя не трогаем** (решение владельца): файл ложится сюда под своим настоящим именем и расширением и открывается двойным щелчком.
/// Переименование с пометкой в имени отвергнуто — бизнес-пользователь не должен разбираться, почему файл перестал открываться.
///
/// Слово одно и то же здесь, в журнале и в итоге обмена («сколько разошлось»): один предмет — одно слово (словарь закона).
pub const ASIDE: &str = "Разошлось";

/// Итог обмена — числами, которые человек прочитает в журнале.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Done {
    pub taken: u32,
    pub given: u32,
    pub conflicts: u32,
    pub skipped: u32,
    /// Обмен шёл в одну сторону: одна из машин разрешает только чтение. Из этого признака окно складывает слова — молчаливого «не
    /// доехало» не бывает.
    pub one_way: bool,
}

/// Кому этот обмен вправе класть файлы.
///
/// **Разрешение — существующий потолок записи, и новых вопросов в карточке от обмена не появилось** (решение владельца 7.12).
/// Направления два, и у каждого свой хозяин:
///
/// * `take` — та сторона кладёт файлы НА ЭТУ машину. Разрешает это ЭТА машина своим потолком и словом своей карточки
///   (`Cfg::may_write`): «только чтение» значит, что та сторона может смотреть, но не класть — ни в базу, ни в папку.
/// * `give` — мы кладём файлы НА ТУ машину. Разрешает это ТА машина, и её слово приезжает на проводе (`Ceiling` в `hello`).
///
/// Хозяин у каждого направления ровно один: спрашивать своё разрешение на то, что делается на чужом диске, — это запрещать человеку
/// у себя то, что он разрешил у себя же.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flow {
    pub give: bool,
    pub take: bool,
}

/// Сложить два разрешения. `mine` — `Cfg::may_write(карточка)`, `theirs` — потолок той машины с провода.
pub fn flow(mine: bool, theirs: Ceiling) -> Flow {
    Flow { give: theirs.allows(), take: mine }
}

/// Отсеять то, на что нет разрешения, — НАЗВАВ причину.
///
/// Пропущенный молча файл это и есть «не доехало, и никто не сказал», от чего спека защищает человека. Поэтому запрещённое действие
/// не исчезает, а становится `Skip` со словами, и попадает в итоговое число «не повезли».
pub fn gated(acts: Vec<Act>, flow: Flow) -> Vec<Act> {
    acts.into_iter()
        .map(|a| match &a {
            Act::Send(p) | Act::DeleteThere(p) if !flow.give => Act::Skip(p.clone(), Why::TheyOnlyRead),
            Act::Receive(p) | Act::Conflict(p) | Act::Delete(p) if !flow.take => Act::Skip(p.clone(), Why::WeOnlyRead),
            _ => a,
        })
        .collect()
}

/// Числа итога по решению. Считается ПО ТОМУ ЖЕ списку, который исполняется, — иначе журнал говорил бы о другом обмене.
pub fn tally(acts: &[Act], flow: Flow) -> Done {
    let mut d = Done { one_way: !flow.give || !flow.take, ..Done::default() };
    for a in acts {
        match a {
            Act::Receive(_) => d.taken += 1,
            Act::Send(_) => d.given += 1,
            Act::Conflict(_) => d.conflicts += 1,
            Act::Skip(..) => d.skipped += 1,
            // Удаления и совпадения в итог числами не идут: человек считает
            // перевезённое, а журнал называет каждое удаление строкой.
            Act::Delete(_) | Act::DeleteThere(_) | Act::Keep(_) => {}
        }
    }
    d
}

/// Карточки с таким ключом в настройках больше нет — обмениваться нечем и не с кем.
pub const NO_CARD: &str = "Этого соединения в настройках больше нет — обмениваться нечем.";

/// Живого подключения нет. Слова те же, что у потока вызовов (`peer::NOT_HELD`): случай для человека один и тот же — связь не
/// держится, — и читать он обязан одно и то же, какой бы рукой ни попросил.
pub const NOT_HELD: &str = "Подключение к этому соединению не держится.\nПодключитесь заново: без живой связи папки не обменять.";

/// **Что говорится ТОЙ стороне, когда у нас не вышло.** Общие слова, и это находка автоматической проверки безопасности 7.12: в
/// первой редакции той стороне уезжала наша подробность — путь к папке на нашем диске, звенья отказа чтения настроек, имя каталога.
/// Человеку на том компьютере это не говорит ничего полезного, а про наш диск рассказывает лишнее; подробность остаётся в НАШЕМ
/// журнале, где её читает хозяин машины.
///
/// Совет всё равно есть: без него та сторона знает только, что не вышло.
pub const NOT_READY_THERE: &str = "На том компьютере папка к обмену не готова.
Попросите проверить папку в карточке соединения.";

/// Папка этого соединения — или отказ СЛОВАМИ, называющий, что заполнить.
///
/// **Запертой кнопки не бывает** (закон окна 7): кнопка «Синхронизировать папку» нажимается всегда, а вот ответить она обязана тем,
/// что человеку делать. Поле зовётся по профилю (`folder::label`), и отказ зовёт его так же — третьего имени у папки нет.
pub fn folder_of(conn: &crate::cfg::Connection) -> Result<PathBuf, String> {
    let label = super::label(super::developer(conn.toolset().unwrap_or("business")));
    let path = conn.project.trim();
    if path.is_empty() {
        return Err(format!("В карточке не заполнена {label} — обмениваться нечем.\nУкажите папку в карточке соединения."));
    }
    let root = PathBuf::from(path);
    if !root.is_dir() {
        return Err(format!("{} «{path}» не найдена на этом компьютере.\nПроверьте путь в карточке соединения.", first_big(label)));
    }
    Ok(root)
}

/// Слово с большой буквы — когда оно стоит первым в строке. Своё, а не `label_big`: то про ПОДПИСЬ ПОЛЯ, а это про начало
/// предложения, и склеивать их значило бы сделать подпись поля заложницей пунктуации.
fn first_big(s: &str) -> String {
    let mut ch = s.chars();
    match ch.next() {
        Some(c) => c.to_uppercase().collect::<String>() + ch.as_str(),
        None => String::new(),
    }
}

/// **Итог обмена словами человека и числами человека.** Одна строка в журнал, и в ней только то, что он сам считает: сколько
/// забрано, сколько отдано, сколько разошлось, сколько не поехало.
///
/// Односторонность называется прямо: иначе человек увидел бы ноль отданных и решил, что программа сломалась.
pub fn said(d: &Done) -> String {
    let mut out = format!("Папка обменялась: забрано {}, отдано {}", d.taken, d.given);
    if d.conflicts > 0 {
        out.push_str(&format!(", разошлось {} (ваши файлы — в папке «{ASIDE}»)", d.conflicts));
    }
    if d.skipped > 0 {
        out.push_str(&format!(", не поехало {}", d.skipped));
    }
    out.push('.');
    if d.one_way {
        out.push_str("\nОбмен шёл в одну сторону: на одном из компьютеров разрешено только чтение.");
    }
    out
}

/// Сколько файлов обмен удаляет за раз без лишних слов. Больше — останавливается и спрашивает человека.
///
/// **Почему порог вообще нужен.** Находка ревью всей работы, и она про потерю работы человека. Правило удаления честное: файл был в
/// снимке, у меня не менялся, у них его нет — значит удалили там. Но «у них его нет» бывает не только от удаления: человек на той
/// машине ПЕРЕНАЗНАЧИЛ папку в карточке или подставил пустую — и первый же обмен снёс бы у меня все шестьдесят тысяч файлов,
/// которых он не удалял. Отличить одно от другого нечем: обе картины на проводе выглядят одинаково.
///
/// Пятьдесят — число, которое человек может восстановить руками, если обмен всё-таки прав. Выше него обмен не выбирает за человека,
/// а останавливается целиком: ни одного удаления и ни одного перевоза, пока он не посмотрит сам.
const DELETE_CAP: usize = 50;

/// Не слишком ли много обмен собрался удалить. `Some(слова)` — остановиться и сказать человеку.
///
/// **Одного числа для этого не довольно, и проверка ревью показала это сразу.** Порог по числу одновременно и спасал от выметания
/// папки, и останавливал совершенно законное: разработчик пересобрал выгрузку, пятьсот файлов исчезло — и обмен отказывался бы
/// НАВСЕГДА, а совет «проверьте и попробуйте снова» вёл в тот же отказ.
///
/// Поэтому спрашивается второе, и оно-то и отличает беду от работы: СКОЛЬКО ИХ ФАЙЛОВ ОСТАЛОСЬ теми же, что в нашем снимке — по
/// пути и по отпечатку. Пересобранная выгрузка сохраняет большинство файлов; переназначенная или опустевшая папка не сохраняет
/// почти ничего. Порог снимается от половины. И выход у человека настоящий: если папка и правда должна опустеть — удалить файлы у
/// себя самому.
///
/// **Чего этот порог НЕ делает: он не защищает от стороны, которая хочет навредить.** Такая сторона удалит файлы у себя, и они
/// честно уйдут у нас — это и есть обмен, о котором человек просил. От злого умысла защищает не порог, а то, кому выдан код, и
/// потолок «только чтение». Порог здесь — страж НЕДОРАЗУМЕНИЯ: переназначенной папки, пустого диска, не того каталога.
pub fn too_much_deleting(acts: &[Act], theirs: &Listing, snap: &super::snapshot::Snapshot) -> Option<String> {
    let n = acts.iter().filter(|a| matches!(a, Act::Delete(_))).count();
    if n <= DELETE_CAP {
        return None;
    }
    // **Та же ли это папка — считается по СОДЕРЖИМОМУ и не по одному файлу.**
    // Находка автоматической проверки безопасности 7.12: одного совпадения
    // ПУТИ хватало, чтобы снять порог, а путь той стороне известен — она его
    // и присылает. Теперь совпасть должны путь И отпечаток, и таких файлов
    // должно остаться не меньше половины прошлого обмена: пересобранная
    // выгрузка столько сохраняет всегда, а переназначенная папка — почти
    // никогда.
    let was = snap.paths().count();
    let kept = theirs.files.iter().filter(|e| snap.hash(&e.path) == Some(e.hash.as_str())).count();
    if was > 0 && kept * 2 >= was {
        return None;
    }
    Some(format!(
        "Обмен остановлен: он собирался удалить у вас {n} файлов, а на том компьютере от прошлого обмена не осталось ни одного.\nТак \
         бывает, когда там в карточке поменяли папку: проверьте её и попробуйте снова.\nА если ваша папка и правда должна опустеть — \
         удалите файлы здесь сами."
    ))
}

/// **Место внутри папки — или отказ.** Единственная дорога от пути из ЧУЖОЙ описи к пути на диске: ею ходят и приём файла, и
/// укладка проигравшего, и удаление.
///
/// **Почему `..` и двоеточия в `plan::unfit` не довольно.** Находка автоматической проверки безопасности 7.12. Опись по ссылкам не
/// ходит (`folder::collect`) — а приём ходил: если внутри папки лежит соединение каталогов `вложения` на `C:\Users`, то путь
/// «вложения/счёт.pdf» никаких запретов не нарушает, и запись по нему уедет за пределы папки. Удаление — туда же: оно сносило бы
/// настоящий файл в чужом каталоге. Своя опись такой путь не родит, но эта приехала с провода.
///
/// Проверяется РАЗРЕШЁННЫЙ путь, а не написанный: только он знает про ссылки. Каталоги при этом создаются до проверки — иначе
/// разрешать нечего, — но создание каталога за пределами папки безвредно, а записи туда не будет.
fn inside(root: &Path, rel: &str) -> anyhow::Result<PathBuf> {
    let dest = root.join(rel);
    let Some(parent) = dest.parent() else { anyhow::bail!("путь «{rel}» ведёт никуда") };
    std::fs::create_dir_all(parent)?;
    let (real_root, real_parent) = (root.canonicalize()?, parent.canonicalize()?);
    if !real_parent.starts_with(&real_root) {
        anyhow::bail!("путь «{rel}» ведёт за пределы папки обмена — скорее всего, внутри папки есть ссылка наружу");
    }
    // Последнее звено — отдельно, и это вторая находка той же проверки
    // безопасности: каталог может быть свой, а САМ ФАЙЛ быть ссылкой. Тогда
    // запись пошла бы через неё в чужую цель. Спрашиваем тип у самой записи
    // (`symlink_metadata` по ссылке не идёт); нет файла — нет и ссылки.
    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if meta.file_type().is_symlink() {
            anyhow::bail!("«{rel}» на этом компьютере — ссылка, а не файл; обмен через ссылки не пишет");
        }
    }
    Ok(dest)
}

/// Увести мой файл в подпапку проигравших и вернуть, куда он лёг.
///
/// Путь внутри подпапки сохраняется целиком (`вложения/счёт.pdf` → `Разошлось/вложения/счёт.pdf`): иначе два файла с одним именем из
/// разных каталогов легли бы друг на друга, и второй обмен съел бы первого проигравшего.
///
/// Если там уже лежит прошлый проигравший — рядом ложится `имя (2).ext`. Расширение остаётся на месте нарочно: это ровно то, что
/// запрещено менять, — файл обязан открываться двойным щелчком. Так же поступает и сам проводник Windows, то есть вид человеку
/// знаком.
pub fn aside(root: &Path, rel: &str) -> anyhow::Result<PathBuf> {
    let from = root.join(rel);
    let mut to = inside(root, &format!("{ASIDE}/{rel}"))?;
    if to.exists() {
        let (stem, ext) = split_name(rel);
        let dir = to.parent().map(Path::to_path_buf).unwrap_or_else(|| root.join(ASIDE));
        let mut free = None;
        for n in 2..1000 {
            let name = if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") };
            let next = dir.join(name);
            if !next.exists() {
                free = Some(next);
                break;
            }
        }
        // Свободного имени не нашлось — ОТКАЗ, а не перезапись. Первая редакция
        // оставляла `to` занятым путём, и тысячный проигравший молча затирал первого
        // — то есть единственную копию правки человека (находка ревю).
        to = free.ok_or_else(|| anyhow::anyhow!("в папке «{ASIDE}» уже лежит тысяча файлов с именем «{rel}» — разберите её"))?;
    }
    std::fs::rename(&from, &to)?;
    Ok(to)
}

/// Имя файла на «до последней точки» и «после». Нужна тут, а не в общем месте: это про ИМЯ ФАЙЛА в папке обмена, и больше ни о чём.
fn split_name(rel: &str) -> (String, String) {
    let name = rel.rsplit('/').next().unwrap_or_default();
    match name.rsplit_once('.') {
        // Точка первым знаком — не расширение, а начало имени (`.gitignore-пример`).
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), ext.to_string()),
        _ => (name.to_string(), String::new()),
    }
}

/// Вопрос человеку, когда профили у пары разные, — или `None`, если спрашивать нечего.
///
/// **Случай законный, но человек обязан узнать, что сейчас поедет** (спека). У разработчика в папке выгрузка конфигурации, у
/// бизнес-пользователя — его документы; обменять их друг с другом можно, и иногда именно это и нужно, но по умолчанию это
/// недоразумение, а не замысел.
///
/// **Спека обещала «спросить и запомнить ответ»; запомнить пока нечего, и это названный долг, а не недосмотр.** Ответить
/// человеку в окне НЕЧЕМ: диалога у обмена нет (он идёт в потоке узла и говорит строками журнала), а пара «запомнить
/// согласие / прочитать согласие» без органа ответа — мёртвый код, который однажды прочтут как работающий (находка ревю:
/// `remember` не звал никто). Поэтому её здесь нет вовсе, а обмен останавливается и называет ДВА настоящих выхода, оба в руках
/// человека. Чтобы «спросить» состоялось, обмену нужен вопрос в окне, а это решение владельца.
pub fn question(mine_developer: bool, theirs_developer: bool) -> Option<String> {
    if mine_developer == theirs_developer {
        return None;
    }
    let (mine, theirs) = (super::label(mine_developer), super::label(theirs_developer));
    Some(format!(
        "На этом компьютере у соединения {mine}, а на том — {theirs}: содержимое у них разное, и обмен сложил бы обе папки \
         вместе.\nПоэтому обмен остановлен.\nЕсли папки и правда надо обменять — поставьте в карточках одинаковый профиль; если нет \
         — поправьте папку в карточке."
    ))
}

/// **Обмен по карточке — один за раз.**
///
/// Находка ревью всей работы. Второе нажатие кнопки посылало вторую команду, и по одной папке шли два обмена сразу: они читают и
/// пишут одни и те же файлы, кладут один и тот же снимок и уводят в подпапку проигравших один и тот же файл дважды. Запертой кнопки
/// закон окна не допускает, поэтому запирается не кнопка, а ПРЕДМЕТ — и ответ человеку словами: «по этому соединению обмен уже
/// идёт».
///
/// Отпускается само: `Taken` роняет запись своим `Drop`, то есть и на пути, которого в коде не видно, — отказе, панике, снятии
/// задачи.
#[derive(Clone, Default)]
pub struct Busy(std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>);

/// Занятая карточка. Пока жива — обмен по ней идёт.
pub struct Taken {
    who: Busy,
    card: String,
}

impl Busy {
    /// Занять карточку под обмен. `None` — по ней уже идёт обмен.
    pub fn take(&self, card: &CardId) -> Option<Taken> {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.insert(card.as_str().to_string()).then(|| Taken { who: self.clone(), card: card.as_str().to_string() })
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.who.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.card);
    }
}

/// Слова человеку, когда он нажал второй раз.
pub const ALREADY: &str = "По этому соединению обмен папкой уже идёт — дождитесь, пока он кончится.";

/// **Что обмен папкой держит НА ПРОЦЕСС** — одним значением, которое ездит вместе.
///
/// Обе половины тут не случайно рядом: «одно хранилище на карточку» и «один обмен по карточке» это один и тот же вопрос с двух
/// сторон — что в этом процессе бывает по карточке в единственном числе. Одно значение вместо двух ещё и не растит без нужды списки
/// параметров в потоке узла, у которого они и без того длинные.
#[derive(Clone, Default)]
pub struct Shared {
    pub stores: super::store::Stores,
    pub busy: Busy,
}

/// Общее обмена этого процесса.
///
/// **Почему одно на процесс, а не параметр.** Это не удобство, а само требование: база хранилища (redb) берёт на файл ИСКЛЮЧИТЕЛЬНЫЙ
/// замок, то есть «одно открытие на процесс» — свойство процесса, а не чья-то договорённость. Второе свойство того же вида —
/// «обмен по карточке один за раз». Протаскивать их через четыре функции звонка (`start_call` → `calling` → круг → `one_round`),
/// которым они не нужны вовсе, значило бы растить списки параметров ради того, что всё равно едино на процесс.
pub fn shared() -> &'static Shared {
    static SHARED: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    SHARED.get_or_init(Shared::default)
}

/// Что обмен знает про ЭТУ сторону. Собирает это зовущий (окно или приём входящего потока), а сама беседа ниже про настройки уже не
/// спрашивает: её дело — провод и диск.
pub struct Side {
    /// Папка обмена этого соединения.
    pub root: PathBuf,
    /// Ключ НАШЕЙ карточки: им подписан снимок и согласие на разные профили.
    pub card: CardId,
    /// Как назвать эту папку той стороне. Чужое пространство имён от нашего отделено типом (`wire::CardRef`).
    pub on_wire: crate::wire::CardRef,
    /// Ключ узла той стороны — вторая половина пары, которой помечены снимок и согласие.
    pub peer: String,
    /// Профиль этой папки: `folder::developer(toolset)`.
    pub developer: bool,
    /// Кому этот обмен вправе класть файлы (`flow`).
    pub flow: Flow,
}

/// Как открылся этот разговор — и одним значением, а не двумя параметрами.
///
/// Два параметра («я нажал» и «вот прочитанная часть описи») разрешали состояния, которых не бывает: нажавший с уже
/// прочитанной описью и ответивший без неё. Здесь обстоятельство одно, и невыразимое состояние не выражается.
pub enum Opened {
    /// Я нажал кнопку: поток открыл я, говорю первым.
    Asked,
    /// Нажали там: первый кадр потока уже прочитан тем, кто его разбирал, — и это ВЕСЬ он, включая карточку, о папке которой речь.
    ///
    /// Карточка лежит здесь, а не отдельным параметром, по той же причине, по которой тут лежит и часть описи: это содержимое
    /// ОДНОГО прочитанного кадра. Разнести его по разным параметрам значит разрешить сборку, в которой карточка от одного кадра, а
    /// опись от другого.
    Answered { card: crate::wire::CardRef, entries: Vec<super::Entry>, last: bool, developer: bool },
}

impl Opened {
    /// Я ли нажал кнопку — им решается встречная правка (`plan::decide`).
    fn i_asked(&self) -> bool {
        matches!(self, Opened::Asked)
    }

    /// Карточка, о папке которой речь, — если её назвал пришедший кадр. У нажавшего кнопку карточка своя, из настроек.
    pub fn card(&self) -> Option<&crate::wire::CardRef> {
        match self {
            Opened::Asked => None,
            Opened::Answered { card, .. } => Some(card),
        }
    }
}

/// **Беседа об обмене — ОДНА на обе стороны, и это главное её свойство.**
///
/// Та же функция с теми же правилами идёт у нажавшего кнопку и у ответившего; различает их один признак `i_asked`. Отсюда всё
/// остальное устройство получается даром, без единого лишнего сообщения:
///
/// * мой `Send` — это их `Receive`, и наоборот; значит отдавать НИЧЕГО НЕ НАДО: каждая сторона тянет к себе то, что решила сама;
/// * мой `DeleteThere` — это их `Delete`; значит удалять у той стороны тоже не надо, она удалит сама;
/// * встречную правку я решаю `Send`, а она — `Conflict`: мой файл едет к ней, её файл ложится в её подпапку. Побеждает нажавший,
///   как велит спека, и ни одна сторона не узнаёт об этом из второго источника.
///
/// Потолок записи складывается у каждой стороны из своих половин и сходится без разговора: моё «им нельзя класть ко мне» — это их
/// «нам нельзя класть туда» (`flow`), потому что обе половины взяты из одного и того же объявленного на проводе слова.
///
/// Порядок на управляющем потоке строгий: сперва описи (нажавший пишет, ответивший читает и отвечает своей), потом каждая сторона
/// тянет своё, потом по кадру итога. Строгий он не из педантизма: опись бывает в мегабайты, и две стороны, пишущие не читая, встали
/// бы друг на друге, когда кончится окно управления потоком.
pub async fn talk(
    side: &Side,
    kit: &Kit,
    store: &super::store::Store,
    channel: &crate::channel::Channel,
    control: &mut crate::channel::Control,
    opened: Opened,
    mut say: impl FnMut(String),
) -> Result<Done, String> {
    let i_asked = opened.i_asked();
    let mine = super::listing(&side.root).map_err(|e| format!("Папку не удалось прочитать: {e}"))?;
    for l in &mine.links {
        say(format!("Ярлык «{l}» в обмен не пошёл: по ссылкам обмен не ходит."));
    }
    // Нечитаемый файл НАЗЫВАЕТСЯ, а не пропускается молча: занят Word, нет
    // прав, исчез между обходом и чтением. Докстрока описи это обещала, а код
    // молчал — находка проверки ревью.
    for (p, why) in &mine.unread {
        say(format!("«{p}» не прочитался и в обмен не пошёл: {why}. Закройте его, если он открыт в программе, и попробуйте снова."));
    }

    // Нажавший говорит первым, ответивший — вторым. Первая часть описи у
    // ответившего уже прочитана (её прочёл тот, кто разбирал первый кадр
    // потока), и приезжает она сюда параметром.
    let theirs;
    let their_dev;
    match opened {
        Opened::Asked => {
            send_listing(control, &side.on_wire, &mine, side.developer).await?;
            (theirs, their_dev) = read_listing(control, None).await?;
        }
        Opened::Answered { entries, last, developer, .. } => {
            (theirs, their_dev) = read_listing(control, Some((entries, last, developer))).await?;
            send_listing(control, &side.on_wire, &mine, side.developer).await?;
        }
    }

    // Разные профили — не везём и объясняем словами. Той стороне едет тот же
    // вопрос целиком: в нём нет ничего про наш диск, только два слова профиля.
    if let Some(q) = question(side.developer, their_dev) {
        let no = crate::wire::Refuse::new(crate::wire::code::NO_FOLDER, q.clone());
        let (send, _) = control.halves();
        let _ = crate::wire::Frame::write(send, &crate::wire::Msg::FolderNo(no)).await;
        return Err(q);
    }

    let snap = super::snapshot::load(kit, &side.card, &side.peer);
    let acts = gated(super::plan::decide(&mine, &theirs, &snap, i_asked), side.flow);
    if let Some(no) = too_much_deleting(&acts, &theirs, &snap) {
        let refuse = crate::wire::Refuse::new(crate::wire::code::NO_FOLDER, NOT_READY_THERE);
        let (send, _) = control.halves();
        let _ = crate::wire::Frame::write(send, &crate::wire::Msg::FolderNo(refuse)).await;
        return Err(no);
    }
    let mut done = tally(&acts, side.flow);
    // Непрочитанное — тоже «не поехало»: в итоге оно обязано быть числом, а не
    // только строками выше.
    done.skipped += mine.unread.len() as u32;

    // Сперва положить в хранилище то, за чем придут, и только потом сказать
    // «готов»: пришедший раньше ввоза получил бы сброс потока вместо файла.
    let (held, refused) = offer(store, &side.root, &acts, &mine).await;
    for (p, why) in refused {
        say(format!("«{p}» не поехал: {why}."));
        done.given = done.given.saturating_sub(1);
        done.skipped += 1;
    }
    {
        let (send, _) = control.halves();
        crate::wire::Frame::write(send, &crate::wire::Msg::FolderReady).await.map_err(|e| e.to_string())?;
    }
    {
        let (send, recv) = control.halves();
        match crate::enroll::first_frame(send, recv).await? {
            crate::wire::Msg::FolderReady => {}
            crate::wire::Msg::FolderNo(no) => return Err(no.text.to_string()),
            other => return Err(format!("та сторона ответила не тем кадром: {}", crate::enroll::named(&other))),
        }
    }

    // Своё — к себе. Тянет каждая сторона сама, поэтому порядок тут ничей:
    // поток на файл открывается на том же канале.
    let by_path: std::collections::HashMap<&str, &super::Entry> = theirs.files.iter().map(|e| (e.path.as_str(), e)).collect();
    let mut landed: Vec<&super::Entry> = Vec::new();
    let mut gone: Vec<&str> = Vec::new();
    for act in &acts {
        match act {
            Act::Receive(p) | Act::Conflict(p) => {
                let Some(e) = by_path.get(p.as_str()).copied() else {
                    say(format!("«{p}» просить не у кого: в описи той стороны его уже нет."));
                    continue;
                };
                if matches!(act, Act::Conflict(_)) {
                    match aside(&side.root, p) {
                        Ok(to) => say(format!(
                            "«{p}» правили на обоих компьютерах: ваш файл лежит теперь в «{}», на его месте — файл с того компьютера.",
                            to.strip_prefix(&side.root).unwrap_or(&to).display()
                        )),
                        Err(why) => {
                            say(format!("«{p}» не переложить в папку «{ASIDE}»: {why}. Файл оставлен как был."));
                            continue;
                        }
                    }
                }
                match take_one(store, channel, &side.on_wire, e, &side.root).await {
                    Ok(()) => landed.push(e),
                    Err(why) => say(format!("«{p}» не доехал: {why}")),
                }
            }
            Act::Delete(p) => match inside(&side.root, p).and_then(|f| Ok(std::fs::remove_file(f)?)) {
                Ok(()) => {
                    gone.push(p.as_str());
                    say(format!("«{p}» удалён: его удалили на том компьютере."));
                }
                Err(e) => say(format!("«{p}» не удалён: {e}")),
            },
            // Причина И совет: отказ без совета оставляет человека с названной
            // бедой и без выхода.
            Act::Skip(p, why) => say(format!("«{p}» не поехал: {why}. {}", why.advice())),
            Act::Send(_) | Act::DeleteThere(_) | Act::Keep(_) => {}
        }
    }
    done.taken = landed.len() as u32;

    // По кадру итога в каждую сторону: числа у каждой стороны свои, и журнал
    // человека говорит о том, что сделала ЕГО машина.
    let out = crate::wire::Msg::FolderDone { taken: done.taken, given: done.given, conflicts: done.conflicts, skipped: done.skipped };
    let (send, _) = control.halves();
    crate::wire::Frame::write(send, &out).await.map_err(|e| e.to_string())?;
    {
        let (send, recv) = control.halves();
        match crate::enroll::first_frame(send, recv).await {
            Ok(crate::wire::Msg::FolderDone { taken, given, .. }) => {
                // Числа приехали ОТ ЛИЦА ТОЙ СТОРОНЫ: её `taken` — что она
                // забрала, её `given` — что отдала. Первая редакция печатала их
                // наизнанку (находка ревью всей работы).
                say(format!("На том компьютере забрали {taken} и отдали {given}."));
                // **«Отдано» — ФАКТ той стороны, а не наше обещание.** Своё
                // число мы знаем только как «собирались отдать»: их потолок мы
                // складываем из слова, объявленного при подключении, а слово
                // ИХ КАРТОЧКИ в него не входит (решение спеки). Значит «отдано
                // 5» могло бы стоять в журнале при нуле принятых у них. Берём
                // их число: оно одно описывает то, что в самом деле случилось.
                done.given = taken;
            }
            Ok(crate::wire::Msg::FolderNo(no)) => return Err(no.text.to_string()),
            Ok(other) => return Err(format!("та сторона ответила не тем кадром: {}", crate::enroll::named(&other))),
            Err(e) => return Err(e),
        }
    }

    // Снимок — состояние ПОСЛЕ обмена, собранное из решения, а не вторым
    // проходом по папке: пересчитать отпечатки заново значит пройти по
    // гигабайтам второй раз за один обмен.
    // Метки отданных блобов держались всю беседу — теперь их можно отпустить:
    // уборка хранилища вправе забрать то, за чем уже пришли.
    drop(held);
    let after = settled(&mine, &landed, &gone);
    if let Err(e) = super::snapshot::save(kit, &side.card, &side.peer, &after) {
        say(format!("Обмен прошёл, но запомнить его не удалось: {e}. Следующий обмен сверит папки заново."));
    }
    Ok(done)
}

/// **Ввезти в хранилище то, за чем та сторона придёт.** Отдаёт метки (их держит беседа, пока идёт) и пути, которые ввезти
/// не удалось, со словами причины.
///
/// **Без этого шага обмен не работает вовсе, и это стоило красного прогона.** Опись считает отпечаток сама (`folder::fingerprint`), и
/// отпечаток этот верный — но байты отдаёт хранилище, а в хранилище файла ещё нет. Первая редакция обмена этот шаг пропустила: обе
/// стороны честно договорились, пошли за файлами и получили сброс потока, потому что отдавать было нечего. `store::add` остался тогда
/// без единого вызывающего — ровно та порода ошибки, на которой эта ветка уже горела однажды.
///
/// **Здесь же и страж «файл изменился, пока шёл обмен»** (случай 5 списка ревью). Ввоз считает отпечаток заново — не лишним проходом,
/// а тем самым, без которого хранилищу нечего отдавать, — и если он не сошёлся с описью, файл поменяли под нами. Такой файл не
/// отдаётся и НАЗЫВАЕТСЯ: он поедет следующим обменом. Второй меры того же (сверки размера) у этого вопроса нет нарочно — одна мера
/// на один вопрос.
pub async fn offer(
    store: &super::store::Store,
    root: &Path,
    acts: &[Act],
    mine: &Listing,
) -> (Vec<iroh_blobs::api::TempTag>, Vec<(String, String)>) {
    let by_path: std::collections::HashMap<&str, &super::Entry> = mine.files.iter().map(|e| (e.path.as_str(), e)).collect();
    let (mut held, mut no) = (Vec::new(), Vec::new());
    for act in acts {
        let Act::Send(p) = act else { continue };
        let Some(e) = by_path.get(p.as_str()).copied() else { continue };
        match store.add(&root.join(p)).await {
            // Метка живёт, пока идёт обмен: без неё уборка хранилища вымела бы
            // блоб раньше, чем та сторона за ним придёт.
            Ok(tag) if tag.hash().to_string() == e.hash => held.push(tag),
            Ok(_) => no.push((p.clone(), "его изменили, пока шёл обмен, — он поедет в следующий раз".to_string())),
            Err(why) => no.push((p.clone(), format!("его не удалось прочитать: {why}"))),
        }
    }
    (held, no)
}

/// Состояние папки после обмена — из описи и того, что в самом деле легло и ушло. Снимок обязан описывать ТО, ЧТО НА ДИСКЕ: записать
/// в него то, что не доехало, значит сказать следующему обмену «этот файл у нас уже был», то есть потерять его навсегда.
fn settled(mine: &Listing, landed: &[&super::Entry], gone: &[&str]) -> Listing {
    let mut files: Vec<super::Entry> =
        mine.files.iter().filter(|e| !gone.contains(&e.path.as_str()) && !landed.iter().any(|l| l.path == e.path)).cloned().collect();
    files.extend(landed.iter().map(|e| (*e).clone()));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Listing { files, links: mine.links.clone(), unread: mine.unread.clone() }
}

/// Отправить опись частями. Предел части — `wire::FOLDER_CHUNK`, и он про предел кадра (там же замер).
async fn send_listing(
    control: &mut crate::channel::Control,
    card: &crate::wire::CardRef,
    l: &Listing,
    developer: bool,
) -> Result<(), String> {
    let (send, _) = control.halves();
    let mut left = l.files.as_slice();
    loop {
        let n = left.len().min(crate::wire::FOLDER_CHUNK);
        let (now, rest) = left.split_at(n);
        let last = rest.is_empty();
        let msg = crate::wire::Msg::FolderListing { card: card.clone(), entries: now.to_vec(), last, developer };
        crate::wire::Frame::write(send, &msg).await.map_err(|e| e.to_string())?;
        if last {
            return Ok(());
        }
        left = rest;
    }
}

/// Прочитать опись той стороны целиком. `first` — часть, прочитанная до нас тем, кто разбирал первый кадр потока.
async fn read_listing(
    control: &mut crate::channel::Control,
    first: Option<(Vec<super::Entry>, bool, bool)>,
) -> Result<(Listing, bool), String> {
    let mut files = Vec::new();
    let mut developer = false;
    let mut done = false;
    if let Some((entries, last, dev)) = first {
        files.extend(entries);
        developer = dev;
        done = last;
    }
    while !done {
        let (send, recv) = control.halves();
        match crate::enroll::first_frame(send, recv).await? {
            crate::wire::Msg::FolderListing { entries, last, developer: dev, .. } => {
                if files.len() + entries.len() > crate::wire::FOLDER_LIMIT {
                    return Err(format!(
                        "В папке на том компьютере больше {} файлов — столько обмен за раз не берёт.\nРазделите папку или обменяйте её \
                         частями.",
                        crate::wire::FOLDER_LIMIT
                    ));
                }
                files.extend(entries);
                developer = dev;
                done = last;
            }
            crate::wire::Msg::FolderNo(no) => return Err(no.text.to_string()),
            other => return Err(format!("та сторона ответила не тем кадром: {}", crate::enroll::named(&other))),
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    // Нечитаемое у ТОЙ стороны называет её журнал, а не наш: про свой диск
    // каждая сторона говорит сама.
    Ok((Listing { files, links: vec![], unread: vec![] }, developer))
}

/// Притянуть один файл: свой поток, наш кадр просьбы, дальше перевозка блоба.
///
/// Файл сперва ложится в хранилище (проверяемым потоком: принимающая сторона сходится с ожидаемым отпечатком или отказывается), и
/// только потом — на своё место в папке. Обратный порядок означал бы недописанный файл на месте настоящего.
async fn take_one(
    store: &super::store::Store,
    channel: &crate::channel::Channel,
    card: &crate::wire::CardRef,
    e: &super::Entry,
    root: &Path,
) -> Result<(), String> {
    let hash: iroh_blobs::Hash = e.hash.parse().map_err(|_| format!("отпечаток «{}» не разобрался", e.hash))?;
    let mut stream = channel.call().await?;
    {
        let (send, _) = stream.halves();
        let msg = crate::wire::Msg::FolderWant { card: card.clone() };
        crate::wire::Frame::write(send, &msg).await.map_err(|e| e.to_string())?;
    }
    let (send, recv, hold) = crate::channel::into_pipe(stream);
    let pair = iroh_blobs::get::StreamPair::new(0, recv, send);
    let got = store.fetch(pair, hash).await;
    drop(hold);
    // Метка живёт до конца укладки: отпустить её раньше значило бы дать уборке
    // забрать принятое прежде, чем оно легло в папку.
    let _tag = got.map_err(|e| e.to_string())?;
    let dest = inside(root, &e.path).map_err(|e| e.to_string())?;
    store.put(hash, &dest).await.map_err(|e| e.to_string())
}

/// Отдать один файл по просьбе той стороны: остаток потока уходит перевозке.
///
/// **Канал при этом обязан держаться ЧЕМ-ТО ЕЩЁ.** Держатель этого потока бросается сразу после отдачи, и если он был последним, канал
/// закроется РАНЬШЕ, чем просящая сторона дочитает байты: закрытие соединения выбрасывает всё, что ещё в пути, и тот
/// читатель увидит «связь потеряна» вместо файла. Замерено 7.12 на отдельном опыте. В работе это выполнено само: обмен идёт, пока
/// жив управляющий поток соединения, и его держатель старше любого файлового.
///
/// Допуск спрашивает ВЫЗЫВАЮЩИЙ (он знает книгу и карточку), а здесь уже только отдача. Что файл не подменили, пока шёл обмен,
/// сторожит не это место, а `offer`: он ввозит отдаваемое и сверяет отпечаток с описью — там же, где проход по файлу всё равно
/// делается. (Прежняя редакция этой строки ссылалась на `store::still`, которого в продукте нет: находка ревью всей работы.)
pub async fn give_one(store: &super::store::Store, control: crate::channel::Control) -> Result<(), String> {
    let (send, recv, hold) = crate::channel::into_pipe(control);
    let out = store.give(0, recv, send).await;
    drop(hold);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("exchange-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// **Та сторона только читает — обмен идёт в одну сторону и говорит об этом.** Забираем, не отдаём; запрещённое не исчезает, а
    /// называет причину и попадает в число «не повезли».
    #[test]
    fn a_read_only_side_makes_the_exchange_one_way() {
        let f = flow(true, Ceiling::ReadOnly);
        assert_eq!(f, Flow { give: false, take: true });

        let acts = vec![
            Act::Send("моё.txt".into()),
            Act::Receive("их.txt".into()),
            Act::DeleteThere("удалил.txt".into()),
            Act::Keep("общий.txt".into()),
        ];
        let out = gated(acts, f);
        assert_eq!(
            out,
            vec![
                Act::Skip("моё.txt".into(), Why::TheyOnlyRead),
                Act::Receive("их.txt".into()),
                Act::Skip("удалил.txt".into(), Why::TheyOnlyRead),
                Act::Keep("общий.txt".into()),
            ]
        );
        let d = tally(&out, f);
        assert!(d.one_way, "односторонность обязана доехать до окна признаком, а не догадкой");
        assert_eq!((d.taken, d.given, d.skipped), (1, 0, 2));
    }

    /// И наоборот: только чтение на ЭТОЙ машине не пускает чужие файлы к нам, но отдавать своё не мешает.
    #[test]
    fn our_own_read_only_stops_what_comes_to_us() {
        let f = flow(false, Ceiling::Full);
        assert_eq!(f, Flow { give: true, take: false });
        let out = gated(vec![Act::Receive("их.txt".into()), Act::Send("моё.txt".into()), Act::Delete("ушло.txt".into())], f);
        assert_eq!(
            out,
            vec![Act::Skip("их.txt".into(), Why::WeOnlyRead), Act::Send("моё.txt".into()), Act::Skip("ушло.txt".into(), Why::WeOnlyRead),]
        );
    }

    /// Обе стороны разрешают — обмен двусторонний, и признака односторонности нет.
    #[test]
    fn two_writing_sides_exchange_both_ways() {
        let f = flow(true, Ceiling::Full);
        assert_eq!(f, Flow { give: true, take: true });
        let acts = vec![Act::Send("моё.txt".into()), Act::Receive("их.txt".into())];
        let out = gated(acts.clone(), f);
        assert_eq!(out, acts, "ни одно действие не тронуто");
        assert!(!tally(&out, f).one_way);
    }

    /// **Проигравший ложится рядом под своим настоящим именем и расширением.** Это требование владельца: бизнес-пользователь обязан
    /// открыть его двойным щелчком, а не разбираться, почему файл перестал открываться.
    #[test]
    fn the_loser_keeps_its_name_and_extension() {
        let root = tmp();
        std::fs::create_dir_all(root.join("вложения")).unwrap();
        std::fs::write(root.join("вложения/счёт 2026-12.pdf"), b"%PDF mine").unwrap();

        let laid = aside(&root, "вложения/счёт 2026-12.pdf").unwrap();
        assert_eq!(laid, root.join(ASIDE).join("вложения/счёт 2026-12.pdf"), "путь внутри подпапки сохранён целиком");
        assert_eq!(laid.file_name().unwrap().to_str().unwrap(), "счёт 2026-12.pdf", "имя и расширение не изменились ни на знак");
        assert_eq!(std::fs::read(&laid).unwrap(), b"%PDF mine", "и содержимое то самое");
        assert!(!root.join("вложения/счёт 2026-12.pdf").exists(), "с прежнего места файл ушёл: туда ляжет чужой");

        // Второй проигравший с тем же именем не съедает первого, и расширение
        // у него по-прежнему на месте.
        std::fs::write(root.join("вложения/счёт 2026-12.pdf"), b"%PDF mine again").unwrap();
        let second = aside(&root, "вложения/счёт 2026-12.pdf").unwrap();
        assert_eq!(second.file_name().unwrap().to_str().unwrap(), "счёт 2026-12 (2).pdf");
        assert_eq!(std::fs::read(&laid).unwrap(), b"%PDF mine", "первый проигравший цел");
        std::fs::remove_dir_all(&root).ok();
    }

    /// **Через ссылку внутри папки на диск не пишут и с него не удаляют.**
    ///
    /// Находка автоматической проверки безопасности 7.12. Опись по ссылкам не ходит — а приём ходил: соединение каталогов `вложения`
    /// на чужой каталог превращает безобидный путь «вложения/счёт.pdf» в запись за пределы папки, а удаление — в снос настоящего
    /// файла в чужом каталоге. Запреты `plan::unfit` тут бессильны: в пути нет ни `..`, ни двоеточия.
    ///
    /// Ссылку заводим настоящую; не вышло — тест честно пропускает себя, а не делает вид, что проверил.
    #[test]
    fn a_link_inside_the_folder_is_not_a_way_out_of_it() {
        let root = tmp();
        let outside = tmp();
        std::fs::write(outside.join("чужое.txt"), b"not yours").unwrap();

        assert!(inside(&root, "вложения/счёт.pdf").is_ok(), "обычный путь внутри папки принимается");

        let link = root.join("наружу");
        if !crate::folder::tests::try_link(&link, &outside) || !link.exists() {
            eprintln!("ссылку завести не вышло — тест пропущен, а не пройден");
            return;
        }
        let no = inside(&root, "наружу/чужое.txt").expect_err("через ссылку писать нельзя");
        assert!(no.to_string().contains("за пределы папки"), "отказ обязан сказать, что случилось: {no}");

        // И последнее звено тоже: каталог свой, а сам файл — ссылка.
        let as_file = root.join("счёт.pdf");
        if crate::folder::tests::try_link(&as_file, &outside) && as_file.exists() {
            let no = inside(&root, "счёт.pdf").expect_err("файл-ссылка — тоже ссылка");
            assert!(no.to_string().contains("ссылка"), "отказ обязан назвать ссылку: {no}");
            std::fs::remove_dir(&as_file).ok();
        }

        std::fs::remove_dir(&link).ok();
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    /// Имя без расширения и имя, начинающееся с точки, тоже остаются собой.
    #[test]
    fn a_name_without_an_extension_stays_whole() {
        assert_eq!(split_name("вложения/README"), ("README".to_string(), String::new()));
        assert_eq!(split_name(".gitignore-пример"), (".gitignore-пример".to_string(), String::new()));
        assert_eq!(split_name("а/б/счёт.2026.pdf"), ("счёт.2026".to_string(), "pdf".to_string()));
    }

    /// **Один обмен по карточке за раз** (находка ревью всей работы). Второе нажатие не заводит второй обмен по той же папке.
    #[test]
    fn one_exchange_per_card_at_a_time() {
        let busy = Busy::default();
        let card: CardId = "b1".into();
        let first = busy.take(&card).expect("первый обмен занимает карточку");
        assert!(busy.take(&card).is_none(), "второй по той же карточке не начинается");
        assert!(busy.take(&"b2".into()).is_some(), "а по другой карточке — пожалуйста");
        drop(first);
        assert!(busy.take(&card).is_some(), "кончился — отпустил, и отпустил сам");
    }

    /// **Обмен целиком, двумя настоящими узлами в одном процессе.**
    ///
    /// Это не макет провода: два узла iroh, настоящий канал через петлю, настоящая перевозка блобов по потоку этого канала, настоящие
    /// папки на диске. Проверяет то, что иначе проверялось бы только двумя машинами: что беседа одна на обе стороны, что каждая
    /// сторона тянет своё, и что встречная правка кончается так, как обещано человеку.
    ///
    /// Правила тут не повторяются — они проверены выше по отдельности. Здесь проверяется, что они СХОДЯТСЯ: после одного нажатия
    /// папки одинаковы.
    #[tokio::test]
    async fn two_sides_make_the_folders_one() {
        use crate::channel::Channels;
        use crate::node::Node;

        let (ka, kb) = (Kit::at(tmp()), Kit::at(tmp()));
        let (ra, rb) = (ka.state_path("папка"), kb.state_path("папка"));
        std::fs::create_dir_all(&ra).unwrap();
        std::fs::create_dir_all(&rb).unwrap();
        std::fs::write(ra.join("моё.txt"), "у меня\n".as_bytes()).unwrap();
        std::fs::write(ra.join("общий.txt"), "одинаково\n".as_bytes()).unwrap();
        std::fs::write(ra.join("спорный.txt"), "правил я\n".as_bytes()).unwrap();
        std::fs::write(rb.join("их.txt"), "у них\n".as_bytes()).unwrap();
        std::fs::write(rb.join("общий.txt"), "одинаково\n".as_bytes()).unwrap();
        std::fs::write(rb.join("спорный.txt"), "правили там\n".as_bytes()).unwrap();

        let a = Node::start(ka.state()).await.unwrap();
        let b = Node::start(kb.state()).await.unwrap();
        // **Хранилище берётся ИЗ РЕЕСТРА, и каждой половиной отдельно** — так же,
        // как в работе (`peer::sync_folder` и `peer::serve_blob` зовут
        // `exchange::shared().stores`). Первая редакция этого теста делила одно
        // открытие на беседу и на отдачу, и поэтому НЕ ВИДЕЛА смертельной находки
        // ревью: в работе второе открытие той же базы redb — отказ «уже открыто»,
        // то есть ни один файл не уехал бы. Теперь тест просит хранилище дважды, как
        // и работа.
        let (reg_a, reg_b) = (super::super::store::Stores::default(), super::super::store::Stores::default());
        let (card_a, card_b): (CardId, CardId) = ("a1".into(), "b1".into());
        let sa = reg_a.of(&ka, &card_a).await.unwrap();
        let sb = reg_b.of(&kb, &card_b).await.unwrap();
        let (cha, chb) = (Channels::default(), Channels::default());

        let side_a = Side {
            root: ra.clone(),
            card: card_a.clone(),
            on_wire: "b1".into(),
            peer: b.id().to_string(),
            developer: false,
            flow: Flow { give: true, take: true },
        };
        let side_b = Side {
            root: rb.clone(),
            card: card_b.clone(),
            on_wire: "a1".into(),
            peer: a.id().to_string(),
            developer: false,
            flow: Flow { give: true, take: true },
        };

        // Принимающая сторона: держит канал и обслуживает потоки — ровно как
        // `peer::answer_calls` и `peer::answering` в работе.
        // Принимающая сторона: держит канал и обслуживает потоки. Беседа уезжает
        // в свою задачу НАРОЧНО — так же устроен и `peer::answer_calls`: пока она
        // идёт, цикл обязан принимать потоки за файлами, иначе та сторона придёт
        // за файлом и не дождётся никого (поймано красным прогоном).
        let accepting = b.clone();
        let chb2 = chb.clone();
        let kb2 = kb.clone();
        let side_b = std::sync::Arc::new(side_b);
        // Приёмник НА МНОГО КРУГОВ: обменов в тесте два — второй проверяет, что
        // обмен ничего не двигает дважды и что удаление переносится.
        let (said, mut result) = tokio::sync::mpsc::unbounded_channel();
        let served = tokio::spawn(async move {
            let conn = accepting.accept().await.unwrap().unwrap();
            let channel = chb2.keep(conn);
            let mut talking = tokio::task::JoinSet::new();
            while let Ok(mut control) = channel.answer().await {
                let first = {
                    let (send, recv) = control.halves();
                    match crate::enroll::first_frame(send, recv).await {
                        Ok(m) => m,
                        Err(_) => break,
                    }
                };
                match first {
                    crate::wire::Msg::FolderListing { entries, last, developer, .. } => {
                        let (side, kit, store, ch) = (side_b.clone(), kb2.clone(), sb.clone(), channel.clone());
                        let said = said.clone();
                        talking.spawn(async move {
                            let out = talk(
                                &side,
                                &kit,
                                &store,
                                &ch,
                                &mut control,
                                Opened::Answered { card: "a1".into(), entries, last, developer },
                                |s| eprintln!("[та сторона] {s}"),
                            )
                            .await;
                            let _ = said.send(out);
                        });
                    }
                    crate::wire::Msg::FolderWant { .. } => {
                        // Второе обращение к реестру за тем же хранилищем — ровно
                        // то, что в работе делает `peer::serve_blob`.
                        let store = reg_b.of(&kb2, &card_b).await.expect("хранилище карточки открывается и второй раз");
                        give_one(&store, control).await.expect("отдача файла обязана пройти");
                    }
                    other => panic!("не тот кадр: {other:?}"),
                }
            }
            while talking.join_next().await.is_some() {}
        });

        let channel = cha.to(&a, by_loopback(&b)).await.expect("канал не поднялся");
        // Своя сторона тоже обслуживает входящие потоки: тянет каждая сторона
        // сама, значит и за нашими файлами придут к нам.
        let serving_a = {
            let channel = channel.clone();
            let (reg_a2, ka2, card_a2) = (reg_a.clone(), ka.clone(), card_a.clone());
            tokio::spawn(async move {
                while let Ok(control) = channel.answer().await {
                    let mut control = control;
                    let first = {
                        let (send, recv) = control.halves();
                        match crate::enroll::first_frame(send, recv).await {
                            Ok(m) => m,
                            Err(_) => return,
                        }
                    };
                    if let crate::wire::Msg::FolderWant { .. } = first {
                        let store = reg_a2.of(&ka2, &card_a2).await.expect("хранилище карточки открывается и второй раз");
                        let _ = give_one(&store, control).await;
                    }
                }
            })
        };

        let mut control = channel.call().await.unwrap();
        let done = talk(&side_a, &ka, &sa, &channel, &mut control, Opened::Asked, |s| eprintln!("[эта сторона] {s}"))
            .await
            .expect("обмен обязан пройти");
        control.end(None).await;

        assert_eq!((done.taken, done.given, done.conflicts), (1, 2, 0), "забрал один, отдал два, своего не уступил: {done:?}");
        assert_eq!(std::fs::read_to_string(ra.join("их.txt")).unwrap(), "у них\n", "их файл доехал ко мне");
        assert_eq!(std::fs::read_to_string(ra.join("спорный.txt")).unwrap(), "правил я\n", "нажимал я — мой файл остался моим");

        let theirs = tokio::time::timeout(std::time::Duration::from_secs(20), result.recv())
            .await
            .expect("та сторона не уложилась в срок")
            .expect("ответившая сторона обязана была вести беседу")
            .expect("и довести её");
        assert_eq!((theirs.taken, theirs.given, theirs.conflicts), (2, 1, 1), "та сторона забрала два и уступила спорный: {theirs:?}");

        assert_eq!(std::fs::read_to_string(rb.join("моё.txt")).unwrap(), "у меня\n", "мой файл доехал к ним");
        assert_eq!(std::fs::read_to_string(rb.join("спорный.txt")).unwrap(), "правил я\n", "на месте спорного — файл нажавшего");
        assert_eq!(
            std::fs::read_to_string(rb.join(ASIDE).join("спорный.txt")).unwrap(),
            "правили там\n",
            "а их файл лежит рядом, целый, под своим именем"
        );

        // Снимок помнит то, что НА ДИСКЕ: следующий обмен не должен считать
        // доехавшее «удалённым у меня».
        let snap = super::super::snapshot::load(&ka, &side_a.card, &side_a.peer);
        assert!(snap.hash("их.txt").is_some(), "доехавший файл записан в снимок");
        assert!(snap.hash("моё.txt").is_some(), "и свой тоже");

        // ---- ВТОРОЙ КРУГ, и он про две самые опасные вещи ----
        //
        // Первая: обмен, у которого всё сошлось, не двигает НИЧЕГО. Иначе
        // человек увидел бы, как файлы ездят туда-сюда без причины, а чужая
        // правка затиралась бы на каждом нажатии.
        //
        // Вторая: удаление переносится. Я удаляю файл у себя, и у той стороны
        // он тоже уходит — потому что ЕЁ решение (по тому же снимку) говорит
        // «удалить у себя». Этого в тестах не было вовсе (находка ревью).
        std::fs::remove_file(ra.join("их.txt")).unwrap();

        let mut second = channel.call().await.unwrap();
        let again = talk(&side_a, &ka, &sa, &channel, &mut second, Opened::Asked, |s| eprintln!("[эта сторона, круг 2] {s}"))
            .await
            .expect("второй обмен обязан пройти");
        second.end(None).await;
        assert_eq!((again.taken, again.given, again.conflicts), (0, 0, 0), "сошедшиеся папки ничего не везут: {again:?}");

        let theirs2 = tokio::time::timeout(std::time::Duration::from_secs(20), result.recv())
            .await
            .expect("та сторона не уложилась в срок на втором круге")
            .expect("второй круг у той стороны тоже был")
            .expect("и дошёл до конца");
        assert_eq!((theirs2.taken, theirs2.given, theirs2.conflicts), (0, 0, 0), "и у неё тоже: {theirs2:?}");
        assert!(!rb.join("их.txt").exists(), "удаление переносится: файл, удалённый у меня, ушёл и у них");
        assert!(rb.join("моё.txt").exists(), "а остальное на месте");
        assert_eq!(
            std::fs::read_to_string(rb.join("спорный.txt")).unwrap(),
            "правил я
",
            "и спорный никуда не поехал второй раз"
        );

        serving_a.abort();
        served.abort();
        std::fs::remove_dir_all(ka.state()).ok();
        std::fs::remove_dir_all(kb.state()).ok();
    }

    /// Адрес узла для звонка внутри процесса — петля и свой порт. Довод тот же, что у одноимённого помощника в `channel.rs`: iroh
    /// кладёт петлю в адрес узла только когда других интерфейсов нет вовсе, а на рабочей машине звонок пошёл бы на свой же адрес в
    /// локальной сети, то есть через брандмауэр, — и тест проверял бы настройки Windows.
    fn by_loopback(node: &crate::node::Node) -> iroh::EndpointAddr {
        let port = node
            .endpoint()
            .bound_sockets()
            .into_iter()
            .find_map(|s| if s.is_ipv4() { Some(s.port()) } else { None })
            .expect("узел обязан был занять порт IPv4");
        iroh::EndpointAddr::new(node.id()).with_ip_addr(std::net::SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), port))
    }

    /// **Папки нет — отказ словами, и в них сказано, что заполнить** (случай 3 списка ревью, шаг 3 задачи 7 плана).
    ///
    /// Запертой кнопки не бывает (закон окна 7): нажать «Синхронизировать папку» можно всегда, а ответ обязан назвать поле — и
    /// назвать его тем же словом, каким оно подписано в карточке.
    #[test]
    fn a_missing_folder_is_refused_with_words_that_name_the_field() {
        // Поле заполняется сразу при создании: clippy прав, что дописывать его
        // следом — это два шага там, где довольно одного.
        let mut conn = crate::cfg::Connection { project: String::new(), ..Default::default() };

        let no = folder_of(&conn).expect_err("пустое поле — отказ");
        assert!(no.contains("папка документов"), "поле названо тем же словом, что в карточке: {no}");
        assert!(no.contains("карточке"), "и сказано, где его заполнить: {no}");

        conn.project = "E:\\такого-каталога-нет-и-не-будет".to_string();
        let no = folder_of(&conn).expect_err("каталога нет — отказ");
        assert!(no.contains("не найдена") && no.contains("такого-каталога-нет"), "названы и беда, и путь: {no}");

        // У разработчика то же поле зовётся иначе, и отказ зовёт его так же.
        conn.profile = "developer".to_string();
        conn.project = String::new();
        let no = folder_of(&conn).expect_err("пустое поле — отказ");
        assert!(no.contains("папка исходников"), "разработчику — его слово: {no}");

        // А настоящий каталог принимается без разговоров.
        let real = tmp();
        conn.project = real.display().to_string();
        assert_eq!(folder_of(&conn).unwrap(), real);
        std::fs::remove_dir_all(&real).ok();
    }

    /// **Итог — числами человека, и подпапка проигравших названа** (шаг 3 задачи 8 плана).
    #[test]
    fn the_tally_speaks_in_numbers_a_person_counts() {
        let d = Done { taken: 3, given: 2, conflicts: 1, skipped: 4, one_way: false };
        let line = said(&d);
        for part in ["забрано 3", "отдано 2", "разошлось 1", ASIDE, "не поехало 4"] {
            assert!(line.contains(part), "в итоге обязано быть «{part}»: {line}");
        }
        assert!(!line.contains("одну сторону"), "двусторонний обмен об односторонности не говорит: {line}");

        let quiet = said(&Done::default());
        assert_eq!(quiet, "Папка обменялась: забрано 0, отдано 0.", "нечего было везти — и строка короткая");

        let one = said(&Done { one_way: true, ..Done::default() });
        assert!(one.contains("в одну сторону") && one.contains("только чтение"), "односторонность называется прямо: {one}");
    }

    /// **Разные профили: не везём и объясняем словами.** Запоминать согласие пока нечем — ответить в окне негде, и мёртвой
    /// пары «запомнить/прочитать» тут нет нарочно (докстрока `question`).
    #[test]
    fn different_profiles_are_refused_with_words() {
        assert!(question(true, true).is_none(), "одинаковым профилям вопрос не нужен");
        assert!(question(false, false).is_none());
        let q = question(false, true).expect("разным профилям — вопрос");
        assert!(q.contains("папка документов") && q.contains("папка исходников"), "вопрос обязан назвать обе папки: {q}");
        assert!(!q.contains("toolset") && !q.contains("developer"), "в вопросе человеку нет кухонных слов: {q}");
        assert!(q.contains("остановлен") && q.contains("профиль"), "сказано и что случилось, и что делать: {q}");
    }

    /// **Обмен не удаляет папку целиком по чужому молчанию** (находка ревю всей работы).
    ///
    /// «У них этого файла нет» бывает не только от удаления: человек на той машине мог переназначить папку в карточке
    /// или подставить пустую. Отличить одно от другого нечем, поэтому выше порога обмен не выбирает за человека, а
    /// останавливается целиком.
    #[test]
    fn a_wholesale_deletion_stops_the_exchange() {
        let hash = "a".repeat(64);
        // Триста файлов прошлого обмена — больше порога и достаточно мало,
        // чтобы тест не писал на диск лишнего.
        let was: Vec<super::super::Entry> =
            (0..300).map(|n| super::super::Entry { path: format!("файл-{n}.txt"), size: 1, hash: hash.clone() }).collect();
        let snap = snap_of(&was);
        let gone: Vec<Act> = was.iter().map(|e| Act::Delete(e.path.clone())).collect();
        let few: Vec<Act> = gone.iter().take(DELETE_CAP).cloned().collect();
        let empty = Listing::default();

        assert!(too_much_deleting(&few, &empty, &snap).is_none(), "порог включительно: столько человек восстановит руками");

        let no = too_much_deleting(&gone, &empty, &snap).expect("триста удалений в опустевшую папку — остановка");
        assert!(no.contains("300") && no.contains("папку"), "названо и сколько, и что проверить: {no}");
        assert!(no.contains("удалите файлы здесь сами"), "и выход у человека есть: {no}");

        // **То же число удалений при ЖИВОЙ папке на той стороне идёт своим
        // чередом.** Разработчик пересобрал выгрузку: файлы исчезли, но хоть
        // один прежний на месте — значит папка та же, и удаление сделал
        // человек. Порог без этого вопроса останавливал законную работу
        // навсегда (находка проверки ревью).
        let alive = Listing { files: was.iter().take(150).cloned().collect(), ..Default::default() };
        assert!(too_much_deleting(&gone, &alive, &snap).is_none(), "половина прежних на месте — папка та же, останавливать нечего");

        // А одного файла (да ещё и присланного той стороной) для снятия порога
        // НЕ довольно: путь ей известен, и порог снимался бы с чужих слов
        // (находка автоматической проверки безопасности).
        let one = Listing { files: vec![was[7].clone()], ..Default::default() };
        assert!(too_much_deleting(&gone, &one, &snap).is_some(), "один совпавший файл порога не снимает");

        // И совпадение ПУТИ при другом содержимом — тоже не папка та же.
        let renamed: Vec<super::super::Entry> =
            was.iter().take(200).map(|e| super::super::Entry { hash: "b".repeat(64), ..e.clone() }).collect();
        let other = Listing { files: renamed, ..Default::default() };
        assert!(too_much_deleting(&gone, &other, &snap).is_some(), "те же имена с другим содержимым — другая папка");

        // Перевоз порога не касается: считаются ТОЛЬКО удаления.
        let moving: Vec<Act> = was.iter().map(|e| Act::Receive(e.path.clone())).collect();
        assert!(too_much_deleting(&moving, &empty, &snap).is_none(), "первый обмен сотни тысяч файлов — законный случай спеки");
    }

    /// Снимок из записей описи — через диск, как в работе: своего входа в `Snapshot` у продукта нет, и заводить его ради теста
    /// значило бы завести вторую дорогу к той же памяти.
    fn snap_of(files: &[super::super::Entry]) -> super::super::snapshot::Snapshot {
        let d = tmp();
        let kit = Kit::at(&d);
        let card: CardId = "b1".into();
        let l = Listing { files: files.to_vec(), ..Default::default() };
        super::super::snapshot::save(&kit, &card, "сторона", &l).unwrap();
        let out = super::super::snapshot::load(&kit, &card, "сторона");
        std::fs::remove_dir_all(&d).ok();
        out
    }
}
