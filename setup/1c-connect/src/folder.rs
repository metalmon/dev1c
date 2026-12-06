//! Опись папки обмена: что в ней лежит и что в обмен не входит.
//!
//! Папка у соединения одна, а зовётся по профилю: у бизнес-пользователя «папка документов», у разработчика «папка исходников»
//! (`gui::panel::folder_label`). Предмет один — место, через которое файлы ходят между двумя машинами, — и опись у него тоже одна.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`.
//!
//! **Опись НЕ выпрямляет имена.** Путь хранится ровно таким, каким лежит на диске: `A.txt` и `a.txt` — две записи, даже на Windows,
//! где файловая система их не различает. Схлопывать их здесь значило бы решать за обмен, какой из двух файлов человека считать
//! настоящим; это решение принимает `plan::decide`, и принимает одинаково на обеих системах.

use common::integrity::{rel, sha256_file, walk, Links};
use std::path::Path;

/// Один файл описи. Отпечаток — тот же sha256, что считает сверка комплекта: второго способа отпечатывать файл в продукте не заводим.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub hash: String,
}

/// Опись папки целиком, по пути по возрастанию. Порядок прибит нарочно: сравнение двух описей и строки журнала не должны зависеть
/// от того, в каком порядке их отдала файловая система.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing(pub Vec<Entry>);

/// Что в обмен не входит.
///
/// **`.git` — первым делом.** Папка разработчика это рабочее дерево git, и у бизнес-пользователя коннектор тоже заводит репозиторий.
/// Слить два дневника по правилу «чей файл новее» значит испортить оба: git хранит в них свою историю, а не содержимое, которым
/// человек обменивается. Дневник остаётся у каждой стороны свой — это решение владельца 6.12 («перенос каналом, git — дневник»).
///
/// Остальное — мусор, который заводят сами программы: временные файлы Office (`~$имя`), служебные файлы проводника, и
/// `ConfigDumpInfo.xml`, который выгрузка 1С пишет каждый раз заново, из-за чего он расходился бы при каждом обмене, ничего не значив.
pub fn excluded(rel_path: &str) -> bool {
    let first = rel_path.split('/').next().unwrap_or_default();
    let name = rel_path.rsplit('/').next().unwrap_or_default();
    first == ".git"
        || rel_path == ".git"
        || name == "ConfigDumpInfo.xml"
        || name == "Thumbs.db"
        || name == "desktop.ini"
        || name.starts_with("~$")
        || name.ends_with(".tmp")
}

/// Снять опись папки. Ссылки обходятся как файлы (`Links::Follow`) — тем же приёмом, что у сверки комплекта.
pub fn listing(root: &Path) -> anyhow::Result<Listing> {
    let mut files = Vec::new();
    walk(root, Links::Follow, &mut files)?;
    let mut out = Vec::with_capacity(files.len());
    for p in files {
        let r = rel(root, &p);
        if excluded(&r) {
            continue;
        }
        let size = p.metadata()?.len();
        out.push(Entry { path: r, size, hash: sha256_file(&p)? });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Listing(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Свой каталог на каждый тест. Имя — из числа, а не из отладочного вида времени: такой вид несёт двоеточия и скобки, и на
    /// NTFS это недопустимое имя каталога (`Неверно задано имя папки`, код 267). Поймано первым же прогоном этих тестов.
    fn tmp() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("folder-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Что в обмен не входит — списком, а не по догадке.
    #[test]
    fn the_diary_and_the_rubbish_stay_out() {
        for out in [
            ".git",
            ".git/config",
            ".git/objects/ab/cd",
            "ConfigDumpInfo.xml",
            "src/ConfigDumpInfo.xml",
            "~$отчёт.xlsx",
            "Thumbs.db",
            "desktop.ini",
            "выгрузка.tmp",
        ] {
            assert!(excluded(out), "«{out}» не должен попадать в обмен");
        }
        for inside in ["src/Catalog.xml", "Счёт 2026-12.pdf", "вложения/договор.docx", "git-инструкция.md", "a/.gitignore-пример.txt"]
        {
            assert!(!excluded(inside), "«{inside}» — обычный файл человека, он обязан быть в описи");
        }
    }

    /// Опись: только настоящие файлы, по порядку, с непустым отпечатком.
    #[test]
    fn the_listing_takes_the_files_and_skips_the_diary() {
        let d = tmp();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join(".git/config"), b"[core]\n").unwrap();
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/Catalog.xml"), b"<x/>").unwrap();
        std::fs::write(d.join("счёт.pdf"), b"%PDF-1.4\n").unwrap();

        let Listing(entries) = listing(&d).unwrap();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["src/Catalog.xml", "счёт.pdf"], "дневник в опись не входит, порядок — по пути");
        assert_eq!(entries[0].size, 4);
        assert!(entries.iter().all(|e| e.hash.len() == 64), "отпечаток у каждой записи");
        std::fs::remove_dir_all(&d).ok();
    }

    /// **Регистр не выпрямляется.** Windows его не различает, Linux различает; опись не решает за человека, какой из двух файлов
    /// настоящий, и обе системы дают одинаковый состав записей. Решение о таких парах принимает `plan::decide`.
    #[test]
    fn the_listing_keeps_the_name_as_the_disk_spells_it() {
        let d = tmp();
        std::fs::write(d.join("Отчёт.txt"), b"big").unwrap();
        let Listing(entries) = listing(&d).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "Отчёт.txt", "имя хранится как на диске, без приведения регистра");
        std::fs::remove_dir_all(&d).ok();
    }
}
