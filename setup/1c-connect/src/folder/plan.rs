//! Решение: что сделать с каждым файлом. Сердце обмена — и ни строки про сеть и диск, чтобы каждое правило проверялось в тестах, а
//! не в живом прогоне двумя машинами.
//!
//! **Решают обе стороны, одинаково.** Та же функция с теми же правилами считается и у нажавшего кнопку, и у ответившего; разница
//! между ними — один признак `i_asked`. Поэтому «моё» и «их» тут всегда от лица считающего, и `Send` у одного отвечает `Conflict`
//! или `Receive` у другого.
//!
//! **Кто побеждает — решает не время файла** (спека). Часы двух машин не сверены, и время при переносе не сохраняется само. Снимок
//! прошлого обмена отвечает на «менялось ли», и этого довольно в трёх случаях из четырёх; в четвёртом, «изменили оба», побеждает
//! сторона, которая нажала кнопку: она здесь и сейчас отвечает за результат, а вторая узнаёт из своей подпапки и журнала.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`, задача 3 плана `2026-12-07-folder-sync.md`.

use super::snapshot::Snapshot;
use super::{excluded, Listing};
use std::collections::{BTreeSet, HashMap};

/// Что делать с одним файлом. Всё — от лица считающего: `Send` отдать своё, `Receive` взять их.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Отдать свой файл: у них его нет либо моё новее по снимку, либо я нажал кнопку и победил.
    Send(String),
    /// Взять их файл: у меня его нет либо моё не менялось с прошлого обмена.
    Receive(String),
    /// Удалить у себя: у них удалили, у меня с прошлого обмена не менялось.
    Delete(String),
    /// Попросить удалить у них: у меня удалили, у них не менялось.
    DeleteThere(String),
    /// Ничего: файлы совпадают.
    Keep(String),
    /// Встречная правка, и я проиграл: беру их файл, а свой кладу в подпапку рядом — под настоящим именем и расширением, чтобы он
    /// открывался двойным щелчком (решение владельца: имя не трогаем).
    Conflict(String),
    /// Не повезём и скажем словами. Единственный исход, который несёт причину: молчаливый пропуск — это и есть то «не доехало и
    /// никто не сказал», от которого спека защищает человека.
    Skip(String, Why),
}

impl Act {
    /// Путь, о котором речь, — для журнала и для исполнителя.
    pub fn path(&self) -> &str {
        match self {
            Act::Send(p) | Act::Receive(p) | Act::Delete(p) | Act::DeleteThere(p) | Act::Keep(p) | Act::Conflict(p) | Act::Skip(p, _) => p,
        }
    }
}

/// Почему файл не повезём — словами человека, как велит словарь закона.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// В имени знак, которого Windows в имени файла не допускает, либо так называется устройство, а не файл.
    Name,
    /// Путь слишком длинный: файл уедет и не ляжет.
    TooLong,
    /// Путь ведёт за пределы папки обмена. Своя опись такого не родит — значит, пришло с той стороны.
    NotOurs,
    /// Два имени, которые Windows считает одним файлом. Записать любое из них значит затереть другое.
    TwoNames,
    /// На том компьютере разрешено только чтение: класть туда файлы нельзя. Отдавать не будем, и это не молчание, а слова.
    TheyOnlyRead,
    /// На этом компьютере разрешено только чтение: той стороне нельзя класть файлы к нам.
    WeOnlyRead,
    /// Короткое имя 8.3: так Windows зовёт сокращённо ДРУГУЮ папку, и файл лёг бы не туда. Своя причина, а не «за пределы папки»:
    /// псевдоним ведёт как раз ВНУТРЬ, и говорить про пределы было бы неправдой (мелкая находка проверки ревью).
    ShortName,
}

impl Why {
    /// **Совет: что человек может сделать.** Отказ без него — это сообщение о беде, а не помощь: он оставляет человека с
    /// названной причиной и без выхода. Приём тот же, что у отказов платформы (`platform::Why::advice`), и заводится он здесь по
    /// той же надобности.
    ///
    /// Советы разные нарочно, хотя причины рядом: «переименуйте один из двух» и «попросите разрешить запись» это разные действия, и
    /// подсказать их обобщённо значит не подсказать ничего.
    pub fn advice(self) -> &'static str {
        match self {
            Why::Name => "Переименуйте файл: уберите из имени знаки, которых Windows не допускает.",
            Why::TooLong => "Положите файл в папку с коротким именем или сократите имя.",
            Why::NotOurs => "Такой файл не обменивается. Если он вам нужен, положите его в саму папку обмена.",
            Why::TwoNames => "Переименуйте один из двух файлов: у Windows это одно имя.",
            Why::TheyOnlyRead => "Попросите разрешить запись в окне программы на том компьютере.",
            Why::WeOnlyRead => "Разрешите запись в меню значка, если хотите принимать файлы.",
            Why::ShortName => "Назовите папку её полным именем — коротким именем обмен не ходит.",
        }
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Why::Name => "в имени есть знак, который Windows в имени файла не допускает",
            Why::TooLong => "путь длиннее, чем принимает Windows",
            Why::NotOurs => "путь ведёт за пределы папки",
            Why::TwoNames => "два имени, которые Windows считает одним файлом",
            Why::TheyOnlyRead => "на том компьютере разрешено только чтение",
            Why::WeOnlyRead => "на этом компьютере разрешено только чтение",
            Why::ShortName => "это короткое имя папки, а не её настоящее имя",
        };
        f.write_str(text)
    }
}

/// Предел длины пути. Считается по пути ВНУТРИ папки, а самой папки `decide` не знает: это мера того, что приехало, а не места, куда
/// ляжет. Остаток до настоящего предела Windows съедает корень папки, и об этом узнает уже исполнитель — у него и путь, и ответ
/// файловой системы.
///
/// **Считается в ЗНАКАХ, как считает их Windows, а не в байтах.** Находка ревью всей работы: `str::len()` даёт байты, и кириллица в
/// UTF-8 занимает два — то есть предел оборачивался в сто тридцать знаков, и законный путь выгрузки отвергался словами «путь
/// длиннее, чем принимает Windows», которые были неправдой. Windows считает кодовые единицы UTF-16, ими и считаем.
const PATH_LIMIT: usize = 260;

/// Имена, которыми в Windows зовутся устройства, а не файлы: `NUL.txt` создать нельзя. Проверяется часть имени до первой точки, без
/// учёта регистра.
const DEVICES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4",
    "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Ляжет ли этот путь на диск — и если нет, то почему.
///
/// **Правило одно на обе системы, и оно строже линуксового НАРОЧНО.** Двоеточие в имени Linux принимает, а Windows нет. Если бы
/// каждая сторона судила по своей файловой системе, такой файл у одной уезжал бы, у другой отвергался, и обмен не сошёлся бы НИКОГДА:
/// каждый круг снова видел бы расхождение и снова его не исправлял. Пара почти всегда windows-овая (к базе 1С иначе не подойти),
/// поэтому судим по Windows везде — одинаковое решение на обеих машинах дороже одного принятого имени.
///
/// Проверяется и то, чего своя опись не родит: `..`, пустое звено, обратная косая, двоеточие диска. Эта опись приехала С ПРОВОДА, и
/// путь из неё станет путём файла, который мы запишем; проверять его на приёме поздно — отсюда и начинается отказ.
fn unfit(path: &str) -> Option<Why> {
    if path.encode_utf16().count() > PATH_LIMIT {
        return Some(Why::TooLong);
    }
    if path.is_empty() || path.starts_with('/') {
        return Some(Why::NotOurs);
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Some(Why::NotOurs);
        }
        if seg.contains('\\') || seg.contains(':') {
            return Some(Why::NotOurs);
        }
        // **Короткое имя 8.3 — не дорога ни к чему.** `GIT~1` это псевдоним
        // каталога `.git` на NTFS (точку в начале 8.3 выразить не умеет, и
        // файловая система заводит короткое имя сама), а `РАЗОШ~1` — псевдоним
        // подпапки проигравших: запись по нему легла бы поверх единственной
        // копии правки человека. Первая редакция ловила только `git~N`
        // (находка ревью всей работы), и этого мало: псевдоним есть у ЛЮБОГО
        // длинного имени. Отвергаем вид «до шести знаков без тильды, тильда,
        // цифры» целиком — своя опись таких имён не рождает, прислать их мог
        // только тот, кто прицелился.
        // Расширение у псевдонима тоже бывает: `Разошлось.старое` Windows
        // коротко зовёт `РАЗОШ~1.СТА` (находка автоматической проверки
        // безопасности 7.12 — первая редакция смотрела на звено целиком и
        // такой вид пропускала). Снимаем одно расширение из трёх знаков и
        // смотрим на основу.
        let stem = match seg.rsplit_once('.') {
            Some((head, ext)) if !head.is_empty() && ext.chars().count() <= 3 => head,
            _ => seg,
        };
        if let Some((head, tail)) = stem.split_once('~') {
            if !head.is_empty() && head.chars().count() <= 6 && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                return Some(Why::ShortName);
            }
        }
        if seg.contains(['<', '>', '"', '|', '?', '*']) || seg.chars().any(|c| (c as u32) < 0x20) {
            return Some(Why::Name);
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Some(Why::Name);
        }
        let stem = seg.split('.').next().unwrap_or_default();
        if DEVICES.iter().any(|d| stem.eq_ignore_ascii_case(d)) {
            return Some(Why::Name);
        }
    }
    None
}

/// Имена, различающиеся ТОЛЬКО регистром, — в нижнем регистре. Пусто почти всегда.
///
/// **Почему их нельзя просто везти, как велел план.** Находка автоматической проверки безопасности 7.12. `A.txt` у меня и `a.txt` у
/// них — на Windows ОДИН файл: запись принятого `a.txt` затирает мой `A.txt` молча, без подпапки проигравшего и без строки журнала,
/// — то есть ровно потеря работы, которую весь этот обмен и стережёт. Шаг 4 задачи 3 плана требовал «считать разными и везти оба» со
/// словами «молчаливого схлопывания не бывает»; схлопывание в этом случае делает не программа, а файловая система, и ответ плана его
/// как раз и устраивал. Решение: не трогать ни одно из двух имён и назвать причину — человек переименует то, которое лишнее.
///
/// Решение одинаково на обеих системах, как план и требовал: сравнение по нижнему регистру не спрашивает, на чём мы работаем.
///
/// Нормализация Unicode (`й` одним знаком против `и` с надстрочным) тут не нужна: Windows сравнивает имена по кодовым единицам без
/// нормализации, Linux — по байтам, значит такая пара — два файла на обеих наших системах. Схлопывает их только macOS, а её тут нет.
fn clashing(paths: &BTreeSet<&str>) -> std::collections::HashSet<String> {
    let mut seen: HashMap<String, &str> = HashMap::with_capacity(paths.len());
    let mut out = std::collections::HashSet::new();
    for p in paths {
        let key = p.to_lowercase();
        match seen.get(&key) {
            Some(first) if first != p => {
                out.insert(key);
            }
            Some(_) => {}
            None => {
                seen.insert(key, p);
            }
        }
    }
    out
}

/// Что делать с каждым файлом двух папок. `i_asked` — эта сторона нажала кнопку.
///
/// Порядок проверок: исключения → есть ли файл у каждой стороны → был ли он в снимке → у кого он менялся → встречная правка.
///
/// Исход на каждый путь ровно один, и пути идут по возрастанию: журнал обмена человек читает глазами, и порядок строк не должен
/// зависеть от того, в каком порядке файловая система отдала каталог.
pub fn decide(mine: &Listing, theirs: &Listing, snap: &Snapshot, i_asked: bool) -> Vec<Act> {
    let m: HashMap<&str, &str> = mine.files.iter().map(|e| (e.path.as_str(), e.hash.as_str())).collect();
    let t: HashMap<&str, &str> = theirs.files.iter().map(|e| (e.path.as_str(), e.hash.as_str())).collect();

    let mut paths: BTreeSet<&str> = m.keys().copied().collect();
    paths.extend(t.keys().copied());
    paths.extend(snap.paths());
    // **Нечитаемый файл — это «есть, но неизвестно какой», а НЕ «нет».**
    // Находка автоматической проверки безопасности 7.12, и она про потерю
    // файла у ТОЙ стороны: файл, занятый Word, в опись не попадает, и без
    // этой строки решение читало бы его как «удалён у меня» и велело бы
    // удалить его у них. С ним не делается ничего: он назван строкой журнала
    // там, где его не прочитали (`exchange::talk`), и второй раз говорить о
    // нём незачем.
    let unread: std::collections::HashSet<&str> = mine.unread.iter().map(|(p, _)| p.as_str()).collect();
    // Исключения — первыми. Своя опись их уже отсеяла, но ИХ опись приехала с
    // провода: там мог оказаться и дневник git, и мусор 1С — от другой версии
    // программы или нарочно.
    paths.retain(|p| !excluded(p));
    let clash = clashing(&paths);

    let mut out = Vec::new();
    for p in paths {
        if unread.contains(p) {
            continue;
        }
        // Два имени, которые Windows считает одним файлом, не трогаем ни с
        // одной стороны: любая запись затёрла бы второй файл.
        if clash.contains(&p.to_lowercase()) {
            out.push(Act::Skip(p.to_string(), Why::TwoNames));
            continue;
        }
        let (mine_now, theirs_now, was) = (m.get(p).copied(), t.get(p).copied(), snap.hash(p));
        // Взять их файл значит записать его у себя этим путём — поэтому
        // пригодность имени спрашивается у всех исходов, которые пишут.
        let take = |act: fn(String) -> Act| match unfit(p) {
            Some(why) => Act::Skip(p.to_string(), why),
            None => act(p.to_string()),
        };
        let act = match (mine_now, theirs_now) {
            // Только у меня: либо новый файл, либо у них удалили.
            (Some(h), None) => match was {
                None => Act::Send(p.to_string()),
                // Удалили у них. Моё с тех пор менялось — удалять нельзя:
                // чужое удаление не вправе стирать мою работу.
                Some(old) if old != h => Act::Send(p.to_string()),
                Some(_) => Act::Delete(p.to_string()),
            },
            // Только у них: либо новый у них, либо удалён у меня.
            (None, Some(h)) => match was {
                None => take(Act::Receive),
                // Удалил я. У них с тех пор менялось — их работу не стираем,
                // файл возвращается ко мне.
                Some(old) if old != h => take(Act::Receive),
                Some(_) => Act::DeleteThere(p.to_string()),
            },
            // У обоих. Совпали — делать нечего.
            (Some(a), Some(b)) if a == b => Act::Keep(p.to_string()),
            (Some(a), Some(b)) => {
                let (i_changed, they_changed) = (was != Some(a), was != Some(b));
                match (i_changed, they_changed) {
                    (true, false) => Act::Send(p.to_string()),
                    (false, true) => take(Act::Receive),
                    // Встречная правка. Побеждает нажавший кнопку; проигравший
                    // ложится в подпапку рядом под своим именем.
                    _ if i_asked => Act::Send(p.to_string()),
                    _ => take(Act::Conflict),
                }
            }
            // Файла нет ни у кого: был в снимке и удалён с обеих сторон. Делать
            // нечего, и строки в журнале такой случай не заслуживает.
            (None, None) => continue,
        };
        out.push(act);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::Entry;

    fn listing(files: &[(&str, &str)]) -> Listing {
        Listing {
            files: files.iter().map(|(p, h)| Entry { path: p.to_string(), size: 1, hash: h.to_string() }).collect(),
            ..Default::default()
        }
    }

    /// Снимок прямо из пар «путь, отпечаток».
    ///
    /// Свой каталог на каждый ВЫЗОВ, и имя из счётчика. Первая редакция брала имя из числа файлов — и два теста с односоставным
    /// снимком получали один и тот же каталог, один и тот же файл снимка (его имя выводится из карточки и стороны, а они тут
    /// одинаковые) и затирали друг друга на ходу. Падало это не всегда, а когда прогон успевал их пересечь: тесты идут
    /// одновременно. Поймано, когда соседние тесты хранилища замедлили прогон.
    fn snap(files: &[(&str, &str)]) -> Snapshot {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let k = std::env::temp_dir().join(format!("plan-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::remove_dir_all(&k).ok();
        std::fs::create_dir_all(&k).unwrap();
        let kit = common::kit::Kit::at(&k);
        let card = crate::cfg::CardId::from("карточка");
        super::super::snapshot::save(&kit, &card, "сторона", &listing(files)).unwrap();
        let s = super::super::snapshot::load(&kit, &card, "сторона");
        std::fs::remove_dir_all(&k).ok();
        s
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// Четыре простых случая, из которых состоит почти весь обмен.
    #[test]
    fn the_four_plain_cases() {
        let acts = decide(
            &listing(&[("моё.txt", A), ("общий.txt", A), ("исчез.txt", A)]),
            &listing(&[("их.txt", A), ("общий.txt", A), ("удалил.txt", A)]),
            &snap(&[("исчез.txt", A), ("общий.txt", A), ("удалил.txt", A)]),
            true,
        );
        assert_eq!(
            acts,
            vec![
                // Был в снимке, у них нет, у меня не менялся — у них удалили.
                Act::Delete("исчез.txt".into()),
                Act::Receive("их.txt".into()),
                Act::Send("моё.txt".into()),
                Act::Keep("общий.txt".into()),
                // Был в снимке, у меня исчез, у них не менялся — удалить у них.
                Act::DeleteThere("удалил.txt".into()),
            ]
        );
    }

    /// **Удаление не затирает чужую работу** (шаг 2 задачи). Был в снимке, у меня исчез, у них ИЗМЕНИЛСЯ: файл возвращается ко мне,
    /// а не вылетает у них. Так же и наоборот: у них удалён, у меня изменён — отдаю своё, а не удаляю.
    #[test]
    fn a_deletion_never_erases_the_other_sides_work() {
        let theirs_changed = decide(&listing(&[]), &listing(&[("счёт.pdf", B)]), &snap(&[("счёт.pdf", A)]), true);
        assert_eq!(theirs_changed, vec![Act::Receive("счёт.pdf".into())], "их правку не стираем");

        let mine_changed = decide(&listing(&[("счёт.pdf", B)]), &listing(&[]), &snap(&[("счёт.pdf", A)]), true);
        assert_eq!(mine_changed, vec![Act::Send("счёт.pdf".into())], "и мою тоже");
    }

    /// **Встречная правка: побеждает нажавший кнопку.** Та же пара описей, разный `i_asked` — и разный исход.
    #[test]
    fn whoever_pressed_the_button_wins_a_counter_edit() {
        let (mine, theirs, was) =
            (listing(&[("счёт.pdf", A)]), listing(&[("счёт.pdf", B)]), snap(&[("счёт.pdf", "0".repeat(64).as_str())]));
        assert_eq!(decide(&mine, &theirs, &was, true), vec![Act::Send("счёт.pdf".into())], "нажал я — моё и поедет");
        assert_eq!(decide(&mine, &theirs, &was, false), vec![Act::Conflict("счёт.pdf".into())], "нажали там — беру их, своё в подпапку");
    }

    /// **Два написания одного имени не везём ни в одну сторону, и говорим почему** (находка 1 ревью, исправленная находкой проверки
    /// безопасности). `A.txt` у меня, `a.txt` у них: план велел «считать разными и везти оба», но на Windows это ОДИН файл, и
    /// принятый `a.txt` затёр бы мой `A.txt` молча — без подпапки проигравшего и без строки журнала. Схлопывает их файловая система,
    /// а не программа, и ответ плана её как раз устраивал. Решение одинаково на обеих системах, как план и требовал.
    #[test]
    fn two_spellings_of_one_name_are_refused_with_words() {
        let acts = decide(&listing(&[("A.txt", A)]), &listing(&[("a.txt", B)]), &Snapshot::default(), true);
        assert_eq!(acts, vec![Act::Skip("A.txt".into(), Why::TwoNames), Act::Skip("a.txt".into(), Why::TwoNames)]);

        // Внутри одной стороны — то же самое: Linux такую пару заводит, а
        // отдать её на Windows значит затереть один файл другим.
        let both_mine = decide(&listing(&[("A.txt", A), ("a.txt", B)]), &listing(&[]), &Snapshot::default(), true);
        assert!(both_mine.iter().all(|a| matches!(a, Act::Skip(_, Why::TwoNames))), "{both_mine:?}");

        // А одно-единственное имя остаётся обычным файлом: правило не ловит лишнего.
        let alone = decide(&listing(&[("A.txt", A)]), &listing(&[]), &Snapshot::default(), true);
        assert_eq!(alone, vec![Act::Send("A.txt".into())]);
    }

    /// **Короткое имя дневника — не дорога в дневник.** `GIT~1` это псевдоним каталога `.git` на NTFS: точку в начале 8.3 выразить
    /// не умеет, и файловая система заводит короткое имя сама. Запись по псевдониму попала бы в настоящий дневник мимо исключений —
    /// а хук git это программа, которую git запускает сам. Своя опись псевдонимов не рождает: прислать их мог только прицелившийся.
    #[test]
    fn the_short_name_of_the_diary_is_not_a_way_into_it() {
        let acts = decide(&listing(&[]), &listing(&[("GIT~1/hooks/post-commit", A), ("git~2/config", A)]), &Snapshot::default(), true);
        assert!(acts.iter().all(|a| matches!(a, Act::Skip(_, Why::ShortName))), "{acts:?}");
        assert_eq!(acts.len(), 2);

        // И псевдоним подпапки проигравших — тоже не дорога в неё: запись по
        // нему легла бы поверх единственной копии правки человека.
        let aside = decide(&listing(&[]), &listing(&[("РАЗОШ~1/счёт.pdf", A), ("РАЗОШ~1.СТА/счёт.pdf", A)]), &Snapshot::default(), true);
        assert!(aside.iter().all(|a| matches!(a, Act::Skip(_, Why::ShortName))), "{aside:?}");
        assert_eq!(aside.len(), 2, "псевдоним с расширением — тоже псевдоним");

        // Человеческое имя с тильдой при этом законно: правило просит короткое
        // начало И цифры до конца звена, а не одну тильду.
        let ordinary = decide(
            &listing(&[]),
            &listing(&[("git~старое.txt", A), ("черновик~правка.docx", A), ("длинноеимя~2.pdf", A)]),
            &Snapshot::default(),
            true,
        );
        assert!(ordinary.iter().all(|a| matches!(a, Act::Receive(_))), "{ordinary:?}");
    }

    /// **Имя, которое не ляжет, отказывается словами, а не молчанием** (находка 2 ревью). Разбирать это на приёме поздно: файл уже
    /// уехал. Правило судит по Windows на любой системе — иначе обмен не сошёлся бы никогда.
    #[test]
    fn a_name_that_will_not_land_is_refused_with_a_reason() {
        // Триста кириллических знаков — это шестьсот байт, но предел в ЗНАКАХ,
        // и перебор тут настоящий. Двести знаков (четыреста байт) законны, и
        // тем же тестом это проверено ниже.
        let long = format!("вложения/{}.pdf", "и".repeat(300));
        let acts = decide(
            &listing(&[]),
            &listing(&[("счёт: декабрь.pdf", A), ("NUL.txt", A), ("хвост.txt ", A), (long.as_str(), A)]),
            &Snapshot::default(),
            true,
        );
        let mut by_path: Vec<(&str, Option<Why>)> = acts
            .iter()
            .map(|a| match a {
                Act::Skip(p, why) => (p.as_str(), Some(*why)),
                other => (other.path(), None),
            })
            .collect();
        // По пути, а не по всей паре: `Ord` у причины отказа продукту не нужен, а тесту довольно порядка путей.
        by_path.sort_by_key(|(p, _)| *p);
        assert_eq!(
            by_path,
            vec![
                ("NUL.txt", Some(Why::Name)),
                (long.as_str(), Some(Why::TooLong)),
                ("счёт: декабрь.pdf", Some(Why::NotOurs)),
                ("хвост.txt ", Some(Why::Name)),
            ],
            "ни одного Receive, и у каждого отказа своя причина"
        );

        // Длинный, но законный путь кириллицей: двести знаков это четыреста
        // байт, и байтовый предел отверг бы его неправдой (находка ревью).
        let fits = format!("вложения/{}.pdf", "и".repeat(200));
        let ok = decide(&listing(&[]), &listing(&[(fits.as_str(), A)]), &Snapshot::default(), true);
        assert_eq!(ok, vec![Act::Receive(fits)], "двести знаков Windows принимает, и мы обязаны");
    }

    /// **Путь, уводящий из папки, не принимается вовсе.** Своя опись такого не родит (по ссылкам она не ходит), а ИХ опись приехала с
    /// провода: путь из неё станет путём файла, который мы запишем. `..` и обратная косая — это запись куда угодно на диске.
    #[test]
    fn a_path_leading_out_of_the_folder_is_refused() {
        let acts = decide(
            &listing(&[]),
            &listing(&[("../наружу.txt", A), ("вложения/../../наружу.txt", A), ("C:/Windows/зло.dll", A), ("x\\y.txt", A)]),
            &Snapshot::default(),
            true,
        );
        assert!(acts.iter().all(|a| matches!(a, Act::Skip(_, Why::NotOurs))), "ни одной записи за пределы папки: {acts:?}");
        assert_eq!(acts.len(), 4, "и ни один из четырёх не потерялся молча");
    }

    /// Все виды отказа — списком, полнота которого держится компилятором.
    ///
    /// Перебор ниже без заглушки: новый вид отказа не скомпилируется, пока его не допишут В ЭТОТ ЖЕ список, стоящий строкой выше.
    /// Это и есть вся защита от «завели седьмую причину и забыли проверить её слова».
    fn every_why() -> Vec<Why> {
        let all = vec![Why::Name, Why::TooLong, Why::NotOurs, Why::TwoNames, Why::TheyOnlyRead, Why::WeOnlyRead, Why::ShortName];
        for w in &all {
            match w {
                Why::Name | Why::TooLong | Why::NotOurs | Why::TwoNames | Why::TheyOnlyRead | Why::WeOnlyRead | Why::ShortName => {}
            }
        }
        all
    }

    /// **Ни одного кухонного слова в отказах обмена** (шаг 1 задачи 8 плана). Тот же приём, что у отказов платформы: спрашиваем у
    /// самой причины, а не выписываем её слова сюда.
    #[test]
    fn the_refusals_say_no_kitchen_words() {
        for why in every_why() {
            let said = format!("{why} {}", why.advice());
            for kitchen in ["блоб", "хеш", "манифест", "синк", "sha256", "blake3", "blobs", "snapshot", "iroh", "redb"] {
                assert!(!said.to_lowercase().contains(kitchen), "{why:?}: на экране кухня — «{kitchen}» в «{said}»");
            }
        }
    }

    /// **У каждого отказа есть совет** (шаг 2 задачи 8). Отказ без совета — сообщение о беде, а не помощь.
    #[test]
    fn every_refusal_ends_with_what_a_person_can_do() {
        for why in every_why() {
            let (said, advice) = (why.to_string(), why.advice());
            assert!(!said.trim().is_empty(), "{why:?}: причина пуста");
            assert!(advice.len() > 20, "{why:?}: совета нет — «{advice}»");
            assert!(advice.ends_with('.'), "{why:?}: совет — целая фраза, а не обрывок: «{advice}»");
            assert!(said.chars().next().unwrap().is_lowercase(), "{why:?}: причина встаёт в середину строки, с маленькой буквы");
        }
    }

    /// **Нечитаемый у меня файл не велит удалять его у них** (находка автоматической проверки безопасности 7.12).
    ///
    /// Файл, занятый Word, в опись не попадает — и без особой строки решение прочитало бы его как «удалён у меня», то есть велело
    /// бы снести у ТОЙ стороны живой файл человека. Про такой файл не делается ничего: он уже назван строкой журнала там, где его
    /// не прочитали.
    #[test]
    fn a_file_we_could_not_read_is_not_a_file_we_deleted() {
        let mut mine = listing(&[("общий.txt", A)]);
        mine.unread = vec![("занят.docx".to_string(), "файл открыт в другой программе".to_string())];
        let theirs = listing(&[("общий.txt", A), ("занят.docx", A)]);
        let was = snap(&[("общий.txt", A), ("занят.docx", A)]);

        let acts = decide(&mine, &theirs, &was, true);
        assert_eq!(acts, vec![Act::Keep("общий.txt".into())], "про нечитаемый файл — ни слова и ни одного действия: {acts:?}");
        assert!(
            !acts.iter().any(|a| matches!(a, Act::DeleteThere(_) | Act::Receive(_))),
            "ни удаления у них, ни перезаписи у себя: {acts:?}"
        );
    }

    /// Дневник git, приехавший в ЧУЖОЙ описи, в решение не попадает: исключения проверяются первыми.
    #[test]
    fn their_listing_cannot_smuggle_the_diary_in() {
        let acts = decide(&listing(&[]), &listing(&[(".git/config", A), ("ConfigDumpInfo.xml", A)]), &Snapshot::default(), true);
        assert!(acts.is_empty(), "ни строки про дневник и мусор: {acts:?}");
    }
}
