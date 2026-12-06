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

/// Правила обмена: потолок записи, разные профили у пары, укладка проигравшего, числа итога.
pub mod exchange;
/// Решение по каждому файлу — чистая функция без сети и диска: сердце обмена проверяется тестами, а не живым прогоном двух машин.
pub mod plan;
/// Снимок прошлого обмена — единственное место, где обмен помнит прошлое: без него «у меня нет» и «у меня удалили» неразличимы.
pub mod snapshot;
/// Хранилище блобов: байты файлов и их проверяемая перевозка. Каталог сносим — источник правды это сама папка.
pub mod store;

use common::integrity::rel;
use std::path::Path;
use std::sync::LazyLock;

/// Подпапка проигравших в нижнем регистре — считается один раз, а не на каждое звено каждого пути: в папке выгрузки их сотни тысяч.
static ASIDE_LOWER: LazyLock<String> = LazyLock::new(|| exchange::ASIDE.to_lowercase());

/// Один файл описи.
///
/// **Отпечаток — blake3, и он же адрес содержимого в хранилище блобов** (`folder::store`): `iroh_blobs::Hash::new` это буквально
/// `blake3::hash`. Поэтому опись и перевозка говорят об одном и том же числе, и запрашивать файл можно прямо отпечатком из описи —
/// без таблицы перевода из одного пространства имён в другое.
///
/// **Почему не sha256 сверки комплекта.** Он тут был бы ВТОРЫМ проходом по тем же гигабайтам: хранилище всё равно посчитает blake3,
/// и на шестидесяти семи тысячах файлов это удвоение работы ради двух разных сумм об одном и том же. Спека говорит прямо:
/// «Отпечаток — один, а не два». Сверка комплекта остаётся на sha256 — это другой предмет (наш комплект, не папка человека), и
/// менять её формат ради обмена незачем.
///
/// Запись ездит и по проводу (`wire::Msg::FolderListing`) — отсюда и разбор. Своего `deny_unknown_fields` у неё нет: правило
/// протокола общее («лишнее поле — добавка внутри договорённой версии»), и заводить ему исключение на одну запись незачем.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub hash: String,
}

/// Опись папки целиком, по пути по возрастанию. Порядок прибит нарочно: сравнение двух описей и строки журнала не должны зависеть
/// от того, в каком порядке их отдала файловая система.
///
/// `links` — ссылки и соединения каталогов, которые в обмен НЕ пошли. Пустым это поле бывает почти всегда, но молчать о нём нельзя:
/// человек положил ярлык в папку намеренно и вправе узнать, что он не поехал.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<Entry>,
    pub links: Vec<String>,
}

/// Что в обмен не входит.
///
/// **`.git` — первым делом.** Папка разработчика это рабочее дерево git, и у бизнес-пользователя коннектор тоже заводит репозиторий.
/// Слить два дневника по правилу «чей файл новее» значит испортить оба: git хранит в них свою историю, а не содержимое, которым
/// человек обменивается. Дневник остаётся у каждой стороны свой — это решение владельца 6.12 («перенос каналом, git — дневник»).
///
/// Остальное — мусор, который заводят сами программы: временные файлы Office (`~$имя`), служебные файлы проводника, и
/// `ConfigDumpInfo.xml`, который выгрузка 1С пишет каждый раз заново, из-за чего он расходился бы при каждом обмене, ничего не значив.
///
/// **Регистр здесь не значит ничего, и `.git` отсеивается на ЛЮБОЙ глубине.** Первая редакция сравнивала побуквенно и только первое
/// звено пути; находка автоматической проверки безопасности 7.12 назвала цену: Windows регистра в именах не различает, значит чужая
/// опись с `.GIT/hooks/post-commit` легла бы в настоящий дневник разработчика — а хук git это программа, которую git запускает сам.
/// Вложенный `вложения/.git/config` та же редакция пропускала вовсе, и это ещё и обычный дефект: чужой дневник ездил бы как файлы.
///
/// **Подпапка проигравших тоже не входит** (`exchange::ASIDE`). Иначе файл, проигравший встречную правку, уехал бы той стороне
/// отдельным файлом — и обмен возвращал бы человеку то, что он только что заменил. Своя у каждой стороны, как и дневник.
/// Сравнение регистра у подпапки проигравших — ПОЛНОЕ, а не ascii-овское: имя у неё кириллическое, и `eq_ignore_ascii_case`
/// «разошлось» от «Разошлось» не отличает в нашу пользу — она их просто не сводит. Находка автоматической проверки безопасности
/// 7.12: путь «разошлось/счёт.pdf» из ЧУЖОЙ описи прошёл бы мимо исключения, а на Windows лёг бы ровно в эту подпапку.
pub fn excluded(rel_path: &str) -> bool {
    if rel_path.split('/').any(|seg| seg.eq_ignore_ascii_case(".git") || seg.to_lowercase() == ASIDE_LOWER.as_str()) {
        return true;
    }
    let name = rel_path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    name == "configdumpinfo.xml" || name == "thumbs.db" || name == "desktop.ini" || name.starts_with("~$") || name.ends_with(".tmp")
}

/// Снять опись папки.
///
/// **По ссылкам обход НЕ идёт, и свой обход тут нужен именно поэтому.** Папка обмена — каталог ЧЕЛОВЕКА, а не наш комплект, и это
/// ровно то различие, которое `integrity::walk` называет своим параметром: в своём каталоге ссылки заводим мы сами и идём по ним, в
/// чужом — ссылка уводит в чужую цель. Соединение каталогов (`mklink /J`, обычная учётная запись, прав администратора не надо) на
/// `C:\Users` отправило бы той стороне содержимое всего профиля: это и есть названный владельцем страх «с машины уедет лишнее».
///
/// `Links::Refuse` тут тоже не годится: он делает одну ссылку отказом на весь обмен, а человек кладёт ярлыки в папку по своим
/// причинам, и терять из-за одного ярлыка всю синхронизацию — наказание не по вине. Поэтому ссылки пропускаются и НАЗЫВАЮТСЯ.
pub fn listing(root: &Path) -> anyhow::Result<Listing> {
    let mut files = Vec::new();
    let mut links = Vec::new();
    collect(root, root, &mut files, &mut links)?;
    let mut out = Vec::with_capacity(files.len());
    for p in files {
        let r = rel(root, &p);
        let size = p.metadata()?.len();
        out.push(Entry { path: r, size, hash: fingerprint(&p)? });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    links.sort();
    Ok(Listing { files: out, links })
}

/// Порог «это разработчик» — ОДИН на программу. Всё, что не `developer`, — бизнес-пользователь, и третьего ответа мы не выдумываем
/// (так же решает `Cfg::toolset`: пусто ⇒ бизнес-пользователь).
///
/// **Почему тут, а не в окне.** Порог спрашивают обе половины: подпись поля в карточке (`gui::panel::folder_label`) и обмен, который
/// работает и в сборке без окна (`exchange::question`). Пока он стоял в окне, бек повторил бы его литералом — две меры на один
/// вопрос, главный разряд дефектов этого дерева.
pub fn developer(toolset: &str) -> bool {
    toolset.trim() == "developer"
}

/// Как зовётся папка этого профиля — в строке для человека. Слова из словаря закона; `label_big` — та же пара для ПОДПИСИ поля, где
/// слово стоит первым. Две записи живут рядом и связаны тестом `the_two_spellings_of_the_folder_are_one_word`.
pub fn label(developer: bool) -> &'static str {
    if developer {
        "папка исходников"
    } else {
        "папка документов"
    }
}

/// То же слово с большой буквы — подпись поля в карточке.
pub fn label_big(developer: bool) -> &'static str {
    if developer {
        "Папка исходников"
    } else {
        "Папка документов"
    }
}

/// Отпечаток файла — blake3, шестьдесят четыре знака hex. То же число, которым адресует содержимое хранилище блобов (докстрока
/// `Entry`), и считается оно один раз на файл: читаем потоком, а не целиком в память, — в папке бывают выгрузки по гигабайту.
pub fn fingerprint(path: &Path) -> anyhow::Result<String> {
    let mut h = blake3::Hasher::new();
    h.update_reader(std::fs::File::open(path)?)?;
    Ok(h.finalize().to_hex().to_string())
}

/// Обход без захода по ссылкам. Тип записи спрашивается у самой записи каталога (`DirEntry::file_type`), а она по ссылке не идёт, —
/// поэтому и соединение каталогов, и висячая ссылка опознаются до того, как их кто-то откроет. Исключения (`excluded`) проверяются
/// ЗДЕСЬ, на относительном пути: `.git` отсеивается целым каталогом, а не файлом за файлом.
fn collect(root: &Path, dir: &Path, files: &mut Vec<std::path::PathBuf>, links: &mut Vec<String>) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        let r = rel(root, &p);
        if excluded(&r) {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            links.push(r);
        } else if ft.is_dir() {
            collect(root, &p, files, links)?;
        } else {
            files.push(p);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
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

    /// Настоящая ссылка `link` на `target`: соединение каталогов на Windows (обычная учётная запись, прав администратора не надо),
    /// символьная на Unix. Ветки разведены атрибутами, а не `cfg!`: тот проверяется в работе, а компилируются обе ветки, и
    /// `std::os::unix` под Windows не существует вовсе.
    #[cfg(windows)]
    pub(crate) fn try_link(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link.display().to_string(), &target.display().to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(not(windows))]
    pub(crate) fn try_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    /// Два написания одного слова — одно слово. Подпись поля отличается от строки в тексте ровно первой буквой, и разойтись им не
    /// дадим: иначе в карточке будет одна папка, а в вопросе человеку — другая.
    #[test]
    fn the_two_spellings_of_the_folder_are_one_word() {
        for dev in [true, false] {
            let (small, big) = (label(dev), label_big(dev));
            let mut ch = small.chars();
            let first = ch.next().unwrap().to_uppercase().collect::<String>();
            assert_eq!(big, format!("{first}{}", ch.as_str()), "подпись поля — то же слово с большой буквы");
        }
        assert!(developer("developer") && !developer("business") && !developer(""), "порог профиля один на программу");
    }

    /// Что в обмен не входит — списком, а не по догадке.
    #[test]
    fn the_diary_and_the_rubbish_stay_out() {
        for out in [
            ".git",
            ".git/config",
            ".git/objects/ab/cd",
            // Регистр и глубина ничего не значат: Windows их не различает, а
            // вложенный дневник — тоже дневник (находка проверки безопасности).
            ".GIT/hooks/post-commit",
            ".Git/config",
            "вложения/.git/config",
            "ConfigDumpInfo.xml",
            "src/ConfigDumpInfo.xml",
            "CONFIGDUMPINFO.XML",
            "~$отчёт.xlsx",
            "Thumbs.db",
            "THUMBS.DB",
            "desktop.ini",
            "Разошлось/счёт.pdf",
            "вложения/Разошлось/счёт.pdf",
            "разошлось/счёт.pdf",
            "РАЗОШЛОСЬ/счёт.pdf",
            "выгрузка.tmp",
            "выгрузка.TMP",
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

        let Listing { files: entries, .. } = listing(&d).unwrap();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["src/Catalog.xml", "счёт.pdf"], "дневник в опись не входит, порядок — по пути");
        assert_eq!(entries[0].size, 4);
        assert!(entries.iter().all(|e| e.hash.len() == 64), "отпечаток у каждой записи");
        std::fs::remove_dir_all(&d).ok();
    }

    /// **По ссылке обход не идёт, и ссылка названа.**
    ///
    /// Находка автоматической проверки безопасности 7.12.2026 на первом же коммите этого файла: я взял `Links::Follow`, скопировав
    /// приём у сверки комплекта, и не заметил, что случай другой — комплект наш, а папка обмена человеческая. Соединение каталогов
    /// на `C:\Users` отправило бы той стороне весь профиль. Тест ставит ссылку на соседний каталог с файлом и требует, чтобы файла
    /// в описи не было, а ссылка была названа.
    ///
    /// Ссылку заводим настоящую, а не выдуманную; не вышло (на Windows без прав администратора обычная символьная ссылка запрещена) —
    /// тест честно пропускает себя, а не делает вид, что проверил.
    #[test]
    fn the_listing_does_not_walk_through_a_link() {
        let d = tmp();
        let outside = tmp();
        std::fs::write(outside.join("чужое.txt"), b"not yours").unwrap();
        std::fs::write(d.join("своё.txt"), b"mine").unwrap();

        let link = d.join("наружу");
        if !try_link(&link, &outside) || !link.exists() {
            eprintln!("ссылку завести не вышло — тест пропущен, а не пройден");
            return;
        }

        let l = listing(&d).unwrap();
        let paths: Vec<&str> = l.files.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["своё.txt"], "по ссылке обход не идёт: чужого файла в описи быть не должно");
        assert_eq!(l.links, vec!["наружу".to_string()], "и ссылка названа, а не проглочена молча");

        std::fs::remove_dir(&link).ok();
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    /// **Регистр не выпрямляется.** Windows его не различает, Linux различает; опись не решает за человека, какой из двух файлов
    /// настоящий, и обе системы дают одинаковый состав записей. Решение о таких парах принимает `plan::decide`.
    #[test]
    fn the_listing_keeps_the_name_as_the_disk_spells_it() {
        let d = tmp();
        std::fs::write(d.join("Отчёт.txt"), b"big").unwrap();
        let Listing { files: entries, .. } = listing(&d).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "Отчёт.txt", "имя хранится как на диске, без приведения регистра");
        std::fs::remove_dir_all(&d).ok();
    }
}
