//! Снимок прошлого обмена: что лежало в папке, когда стороны в последний раз сошлись.
//!
//! **Зачем он вообще нужен.** Без него «файла у меня нет» и «файл у меня удалили» — одно и то же состояние, и правило удаления
//! невыразимо вовсе: обмен либо не удаляет ничего (тогда удалённый файл возвращается с той стороны вечно), либо удаляет всё, чего у
//! одной стороны нет (тогда первый же обмен с новой машиной выметет папку). Снимок и есть то третье знание, которое различает эти два
//! случая, — и единственное место, где обмен хранит прошлое.
//!
//! **Не знаем — значит изменилось.** Снимка нет, файл не читается, строка в нём битая: всё это даёт `changed == true`. Ошибка в эту
//! сторону стоит лишнего перевоза байт; ошибка в другую — чужой работы, которую сочли неизменной и затёрли.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`, задача 2 плана `2026-12-07-folder-sync.md`.

use super::{Entry, Listing};
use crate::cfg::CardId;
use common::integrity::sha256_text;
use common::kit::{write_text, Kit};
use std::collections::HashMap;
use std::path::PathBuf;

/// Путь → отпечаток, каким файл был на прошлом обмене.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot(HashMap<String, String>);

impl Snapshot {
    /// Изменился ли файл с прошлого обмена. Неизвестный путь — изменился: см. «не знаем — значит изменилось» в начале файла.
    pub fn changed(&self, e: &Entry) -> bool {
        self.0.get(&e.path).map(String::as_str) != Some(e.hash.as_str())
    }

    /// Чем файл был, если он вообще был. Отвечает и на «был ли»: `None` значит, что про этот путь мы ничего не знаем, —
    /// а именно этим `decide` отличает «у меня удалили» от «у меня никогда не было».
    pub fn hash(&self, path: &str) -> Option<&str> {
        self.0.get(path).map(String::as_str)
    }

    /// Все пути снимка. Нужны правилу удаления: исчезнувший файл виден только отсюда — в описях его уже нет ни у кого.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Имя файла снимка в каталоге состояния комплекта.
///
/// **Ключ карточки и сторона в имя НЕ подставляются, хотя имя и выводится из них обоих.** Ключ карточки человек правит рукой в
/// `1c-connect.toml` (`CardId` чистится от невидимого, но не от `\` , `/` и `..`), а сторона приезжает с провода. Подставить такую
/// строку в имя файла значило бы дать правленому руками файлу настроек и чужой машине выбирать, КУДА мы пишем, — за пределы каталога
/// состояния включительно. Поэтому в имени стоит отпечаток пары, а не пара.
///
/// **Почему и сторона, а не одна карточка.** У карточки бывает несколько зачисленных сторон, и прошлый обмен у каждой свой. Один
/// снимок на карточку означал бы, что второй партнёр читает чужое прошлое: файл, которого у него не было никогда, выглядел бы как
/// «был и удалён у меня» — и правило удаления вынесло бы его с той стороны.
fn file(card: &CardId, peer: &str) -> String {
    // Разделитель — перевод строки: ни в ключе карточки (`cleaned` с одной
    // разрешённой строкой), ни в ключе узла его быть не может, значит пара
    // «карточка, сторона» разбирается однозначно.
    let print = sha256_text(&format!("{}\n{peer}", card.as_str()));
    format!("folder-{}.txt", &print[..16])
}

fn path(kit: &Kit, card: &CardId, peer: &str) -> PathBuf {
    kit.state_path(&file(card, peer))
}

/// Прочитать снимок прошлого обмена этой карточки с этой стороной.
///
/// Отказа не отдаёт нарочно: любое «не прочиталось» — это пустой снимок, то есть «про эту папку мы ничего не помним», а это
/// безопасное состояние (всё считается изменившимся). Отдавать тут ошибку значило бы останавливать обмен из-за испорченного КЭША,
/// тогда как источник правды — сама папка.
pub fn load(kit: &Kit, card: &CardId, peer: &str) -> Snapshot {
    let text = std::fs::read_to_string(path(kit, card, peer)).unwrap_or_default();
    let mut map = HashMap::new();
    for line in text.lines() {
        // Битая строка пропускается, а не роняет чтение: в худшем случае файл
        // считается изменившимся и поедет ещё раз.
        if let Some((hash, p)) = line.split_once('\t') {
            if !hash.is_empty() && !p.is_empty() {
                map.insert(p.to_string(), hash.to_string());
            }
        }
    }
    Snapshot(map)
}

/// Записать опись как новый снимок прошлого обмена.
///
/// Формат — построчный «отпечаток<таб>путь», как `checksums.txt` комплекта: тот же разбор, та же починка глазами, и ни одного нового
/// формата в продукте. Разделитель — табуляция: на Windows её в имени файла не бывает вовсе (знаки управления запрещены), а путь
/// берётся от первой табуляции до конца строки, поэтому табуляция внутри имени на Linux ничего не ломает.
///
/// Путь с переводом строки (Linux такое имя допускает) в снимок не идёт: он разломал бы строку на две, и половина разобралась бы как
/// путь несуществующего файла — то есть как файл, который «был и удалён у меня». Такому призраку правило удаления велело бы снести
/// файл на той стороне. Лучше считать такой файл вечно изменившимся: он будет перевезён лишний раз и никогда не удалён по ошибке.
pub fn save(kit: &Kit, card: &CardId, peer: &str, l: &Listing) -> anyhow::Result<()> {
    let mut text = String::new();
    for e in l.files.iter().filter(|e| !e.path.contains('\n')) {
        text.push_str(&e.hash);
        text.push('\t');
        text.push_str(&e.path);
        text.push('\n');
    }
    write_text(&path(kit, card, peer), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit() -> Kit {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("snap-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        Kit::at(d)
    }

    fn entry(path: &str, hash: &str) -> Entry {
        Entry { path: path.to_string(), size: 1, hash: hash.to_string() }
    }

    /// **Снимка нет — изменилось всё.** Первый обмен с машиной не вправе выглядеть как «тут всё и так одинаково».
    #[test]
    fn without_a_snapshot_everything_counts_as_changed() {
        let k = kit();
        let s = load(&k, &"b1".into(), "п1");
        assert!(s.is_empty());
        assert!(s.changed(&entry("счёт.pdf", "a".repeat(64).as_str())), "не знаем — значит изменилось");
        assert_eq!(s.hash("счёт.pdf"), None);
        std::fs::remove_dir_all(k.state()).ok();
    }

    /// **Снимок — на карточку И на сторону.** Иначе второй партнёр прочитает чужое прошлое, и файл, которого у него не было
    /// никогда, станет для правила удаления «тем, что удалили у меня».
    #[test]
    fn the_snapshot_belongs_to_one_card_and_one_side() {
        let k = kit();
        let card: CardId = "b1".into();
        let l = Listing { files: vec![entry("счёт.pdf", &"a".repeat(64))], links: vec![] };
        save(&k, &card, "п1", &l).unwrap();

        assert!(!load(&k, &card, "п1").is_empty(), "своя сторона своё прошлое помнит");
        assert!(load(&k, &card, "п2").is_empty(), "у второго партнёра прошлое своё, и оно пустое");
        assert!(load(&k, &"b2".into(), "п1").is_empty(), "у другой карточки папка другая");
        std::fs::remove_dir_all(k.state()).ok();
    }

    /// Круг: записали — прочитали — тот же состав, и `changed` отвечает по отпечатку, а не по наличию пути.
    #[test]
    fn the_snapshot_survives_the_round_trip() {
        let k = kit();
        let card: CardId = "b1".into();
        let (old, new) = ("a".repeat(64), "b".repeat(64));
        let l = Listing {
            files: vec![entry("вложения/договор.docx", &old), entry("счёт.pdf", &old)], links: vec!["наружу".to_string()]
        };
        save(&k, &card, "п1", &l).unwrap();

        let s = load(&k, &card, "п1");
        let mut paths: Vec<&str> = s.paths().collect();
        paths.sort();
        assert_eq!(paths, vec!["вложения/договор.docx", "счёт.pdf"], "состав тот же");
        assert!(!s.changed(&entry("счёт.pdf", &old)), "тот же отпечаток — не менялось");
        assert!(s.changed(&entry("счёт.pdf", &new)), "другой отпечаток — менялось");
        assert_eq!(s.hash("счёт.pdf"), Some(old.as_str()));
        std::fs::remove_dir_all(k.state()).ok();
    }

    /// **Имя с переводом строки не рождает призрака.** На Linux такое имя законно, а формат снимка построчный: половина имени
    /// разобралась бы как путь файла, которого нет, то есть как «был и удалён у меня», — и правило удаления снесло бы его у той
    /// стороны. Такой файл остаётся вечно изменившимся, и это дешевле.
    #[test]
    fn a_name_with_a_line_break_never_enters_the_snapshot() {
        let k = kit();
        let card: CardId = "b1".into();
        let l = Listing { files: vec![entry("две\nстроки.txt", &"a".repeat(64))], links: vec![] };
        save(&k, &card, "п1", &l).unwrap();

        let s = load(&k, &card, "п1");
        assert!(s.is_empty(), "ни самой записи, ни её половины: призрака в снимке нет");
        std::fs::remove_dir_all(k.state()).ok();
    }
}
