//! Обмен папкой: правила того, что происходит на диске и чего не происходит вовсе.
//!
//! Решение, что делать с каждым файлом, принимает `plan::decide` — тут то, что остаётся после него: потолок записи (кто кому вправе
//! класть файлы), разные профили у пары, укладка проигравшего и числа для журнала. Провод — в `sync` ниже, и он тонкий нарочно: всё,
//! что можно проверить без двух машин, проверяется без них.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`, задача 6 плана `2026-12-07-folder-sync.md`.

use super::plan::{Act, Why};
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
    let mut to = root.join(ASIDE).join(rel);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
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

    /// Имя без расширения и имя, начинающееся с точки, тоже остаются собой.
    #[test]
    fn a_name_without_an_extension_stays_whole() {
        assert_eq!(split_name("вложения/README"), ("README".to_string(), String::new()));
        assert_eq!(split_name(".gitignore-пример"), (".gitignore-пример".to_string(), String::new()));
        assert_eq!(split_name("а/б/счёт.2026.pdf"), ("счёт.2026".to_string(), "pdf".to_string()));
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
