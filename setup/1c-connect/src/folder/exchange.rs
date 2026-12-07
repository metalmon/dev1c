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
use common::kit::{write_text, Kit};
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
        for n in 2..1000 {
            let name = if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") };
            let next = dir.join(name);
            if !next.exists() {
                to = next;
                break;
            }
        }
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
/// Спрашивается ОДИН раз на пару: ответ помнит `remember`, читает `agreed`.
pub fn question(mine_developer: bool, theirs_developer: bool) -> Option<String> {
    if mine_developer == theirs_developer {
        return None;
    }
    let (mine, theirs) = (super::label(mine_developer), super::label(theirs_developer));
    Some(format!(
        "На этом компьютере у соединения {mine}, а на том — {theirs}.\nОбменять их можно, но содержимое у них разное: обмен сложит \
         файлы обеих папок вместе.\nЕсли это и нужно — разрешите обмен для этого соединения; если нет — поправьте папку в карточке."
    ))
}

/// Файл согласия на обмен разными профилями: на карточку И на сторону, как снимок (там же довод).
fn agreement(kit: &Kit, card: &CardId, peer: &str) -> PathBuf {
    kit.state_path(&format!("folder-ok-{}.txt", super::snapshot::pair_print(card, peer)))
}

/// Человек уже разрешил обмен разными профилями для этой пары?
pub fn agreed(kit: &Kit, card: &CardId, peer: &str) -> bool {
    std::fs::read_to_string(agreement(kit, card, peer)).map(|s| s.trim() == "on").unwrap_or(false)
}

/// Запомнить ответ человека. Отказ не проглатывается: не записанное согласие значит, что вопрос придёт снова, и знать об этом должен
/// зовущий, а не тишина.
pub fn remember(kit: &Kit, card: &CardId, peer: &str) -> anyhow::Result<()> {
    write_text(&agreement(kit, card, peer), "on\n")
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

    // Разные профили: спрашиваем ОДИН раз на пару и не везём, пока не ответили.
    if !agreed(kit, &side.card, &side.peer) {
        if let Some(q) = question(side.developer, their_dev) {
            let no = crate::wire::Refuse::new(crate::wire::code::NO_FOLDER, q.clone());
            let (send, _) = control.halves();
            let _ = crate::wire::Frame::write(send, &crate::wire::Msg::FolderNo(no)).await;
            return Err(q);
        }
    }

    let snap = super::snapshot::load(kit, &side.card, &side.peer);
    let acts = gated(super::plan::decide(&mine, &theirs, &snap, i_asked), side.flow);
    let mut done = tally(&acts, side.flow);

    // Сперва положить в хранилище то, за чем придут, и только потом сказать
    // «готов»: пришедший раньше ввоза получил бы сброс потока вместо файла.
    for (p, why) in offer(store, &side.root, &acts, &mine).await {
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
            Ok(crate::wire::Msg::FolderDone { taken, given, .. }) => say(format!("На том компьютере забрали {given} и отдали {taken}.")),
            Ok(crate::wire::Msg::FolderNo(no)) => return Err(no.text.to_string()),
            Ok(other) => return Err(format!("та сторона ответила не тем кадром: {}", crate::enroll::named(&other))),
            Err(e) => return Err(e),
        }
    }

    // Снимок — состояние ПОСЛЕ обмена, собранное из решения, а не вторым
    // проходом по папке: пересчитать отпечатки заново значит пройти по
    // гигабайтам второй раз за один обмен.
    let after = settled(&mine, &landed, &gone);
    if let Err(e) = super::snapshot::save(kit, &side.card, &side.peer, &after) {
        say(format!("Обмен прошёл, но запомнить его не удалось: {e}. Следующий обмен сверит папки заново."));
    }
    Ok(done)
}

/// **Ввезти в хранилище то, за чем та сторона придёт.** Возвращает пути, которые ввезти не удалось, со словами причины.
///
/// **Без этого шага обмен не работает вовсе, и это стоило красного прогона.** Опись считает отпечаток сама (`folder::fingerprint`), и
/// отпечаток этот верный — но байты отдаёт хранилище, а в хранилище файла ещё нет. Первая редакция обмена этот шаг пропустила: обе
/// стороны честно договорились, пошли за файлами и получили сброс потока, потому что отдавать было нечего. `store::add` остался тогда
/// без единого вызывающего — ровно та порода ошибки, на которой эта ветка уже горела однажды.
///
/// **Здесь же и страж «файл изменился, пока шёл обмен»** (случай 5 списка ревью). Ввоз считает отпечаток заново — не лишним проходом,
/// а тем самым, без которого хранилищу нечего отдавать, — и если он не сошёлся с описью, файл поменяли под нами. Такой файл не
/// отдаётся и НАЗЫВАЕТСЯ: он поедет следующим обменом. Второй мерой того же (сверкой размера) этот случай не ловится — одна мера на
/// один вопрос.
pub async fn offer(store: &super::store::Store, root: &Path, acts: &[Act], mine: &Listing) -> Vec<(String, String)> {
    let by_path: std::collections::HashMap<&str, &super::Entry> = mine.files.iter().map(|e| (e.path.as_str(), e)).collect();
    let mut no = Vec::new();
    for act in acts {
        let Act::Send(p) = act else { continue };
        let Some(e) = by_path.get(p.as_str()).copied() else { continue };
        match store.add(&root.join(p)).await {
            Ok(h) if h.to_string() == e.hash => {}
            Ok(_) => no.push((p.clone(), "его изменили, пока шёл обмен, — он поедет в следующий раз".to_string())),
            Err(why) => no.push((p.clone(), format!("его не удалось прочитать: {why}"))),
        }
    }
    no
}

/// Состояние папки после обмена — из описи и того, что в самом деле легло и ушло. Снимок обязан описывать ТО, ЧТО НА ДИСКЕ: записать
/// в него то, что не доехало, значит сказать следующему обмену «этот файл у нас уже был», то есть потерять его навсегда.
fn settled(mine: &Listing, landed: &[&super::Entry], gone: &[&str]) -> Listing {
    let mut files: Vec<super::Entry> =
        mine.files.iter().filter(|e| !gone.contains(&e.path.as_str()) && !landed.iter().any(|l| l.path == e.path)).cloned().collect();
    files.extend(landed.iter().map(|e| (*e).clone()));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Listing { files, links: mine.links.clone() }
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
    Ok((Listing { files, links: vec![] }, developer))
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
    got.map_err(|e| e.to_string())?;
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
/// Допуск спрашивает ВЫЗЫВАЮЩИЙ (он знает книгу и карточку), а здесь уже только отдача. Перед отдачей файл сверяется с описью
/// (`store::still`): ввезён он был ссылкой, и человек мог сохранить поверх, пока шёл обмен.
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
        // Хранилище общее для беседы и для отдачи файлов — отсюда `Arc`: за нашими
        // файлами приходят в соседнем потоке, пока беседа идёт в этом.
        let sa = std::sync::Arc::new(super::super::store::open(&ka).await.unwrap());
        let sb = std::sync::Arc::new(super::super::store::open(&kb).await.unwrap());
        let (cha, chb) = (Channels::default(), Channels::default());

        let side_a = Side {
            root: ra.clone(),
            card: "a1".into(),
            on_wire: "b1".into(),
            peer: b.id().to_string(),
            developer: false,
            flow: Flow { give: true, take: true },
        };
        let side_b = Side {
            root: rb.clone(),
            card: "b1".into(),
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
        let (said, result) = tokio::sync::oneshot::channel();
        let served = tokio::spawn(async move {
            let conn = accepting.accept().await.unwrap().unwrap();
            let channel = chb2.keep(conn);
            let mut said = Some(said);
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
                        let said = said.take().expect("опись приезжает один раз");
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
                        give_one(&sb, control).await.expect("отдача файла обязана пройти");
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
            let sa = sa.clone();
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
                        let _ = give_one(&sa, control).await;
                    }
                }
            })
        };

        let mut control = channel.call().await.unwrap();
        let done = talk(&side_a, &ka, &sa, &channel, &mut control, Opened::Asked, |s| eprintln!("[эта сторона] {s}"))
            .await
            .expect("обмен обязан пройти");
        serving_a.abort();

        assert_eq!((done.taken, done.given, done.conflicts), (1, 2, 0), "забрал один, отдал два, своего не уступил: {done:?}");
        assert_eq!(std::fs::read_to_string(ra.join("их.txt")).unwrap(), "у них\n", "их файл доехал ко мне");
        assert_eq!(std::fs::read_to_string(ra.join("спорный.txt")).unwrap(), "правил я\n", "нажимал я — мой файл остался моим");

        let theirs = tokio::time::timeout(std::time::Duration::from_secs(20), result).await.expect("та сторона не уложилась в срок");
        let theirs = theirs.expect("ответившая сторона обязана была вести беседу").expect("и довести её");
        served.abort();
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

    /// **Разные профили: спрашиваем словами и помним ответ.** Первый обмен не везёт, а объясняет, что сейчас поедет.
    #[test]
    fn different_profiles_ask_once_and_remember() {
        assert!(question(true, true).is_none(), "одинаковым профилям вопрос не нужен");
        assert!(question(false, false).is_none());
        let q = question(false, true).expect("разным профилям — вопрос");
        assert!(q.contains("папка документов") && q.contains("папка исходников"), "вопрос обязан назвать обе папки: {q}");
        assert!(!q.contains("toolset") && !q.contains("developer"), "в вопросе человеку нет кухонных слов: {q}");

        let k = {
            let d = tmp();
            Kit::at(d)
        };
        let card: CardId = "b1".into();
        assert!(!agreed(&k, &card, "п1"), "по умолчанию согласия нет");
        remember(&k, &card, "п1").unwrap();
        assert!(agreed(&k, &card, "п1"));
        assert!(!agreed(&k, &card, "п2"), "согласие дано про одну сторону, а не про все");
        assert!(!agreed(&k, &"b2".into(), "п1"), "и про одну карточку");
        std::fs::remove_dir_all(k.state()).ok();
    }
}
