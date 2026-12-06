//! Хранилище блобов: через него байты файлов едут между машинами.
//!
//! **Источник правды — сама папка, а это кэш.** Каталог хранилища можно снести целиком в любой момент: следующий обмен снимет опись
//! заново и ввезёт файлы заново. Поэтому он и живёт в состоянии комплекта (`Kit::state_path`), а не в папке человека.
//!
//! **Условие, под которым движок принят: второй копии файла не будет.** Выяснено чтением кода ввоза (`store/fs/import.rs` крейта), а
//! не чёрным ящиком — там явная развилка: файл меньше порога вкладывания читается в память и ложится ВНУТРЬ базы хранилища; иначе,
//! при `ImportMode::TryReference`, в базу ложится ссылка на файл на месте. Порог наш, и у крейта по умолчанию он 16 КиБ — то есть вся
//! выгрузка 1С легла бы внутрь базы вторым экземпляром. Обе настройки стоят здесь, и держит их тест, который ищет содержимое файла в
//! каталоге хранилища, а не пересказывает значения.
//!
//! Спека: `docs/superpowers/specs/2026-12-06-folder-sync-design.md`, задача 4 плана `2026-12-07-folder-sync.md`.

use common::kit::Kit;
use iroh_blobs::api::blobs::AddPathOptions;
use iroh_blobs::api::proto::ImportMode;
use iroh_blobs::store::fs::options::{InlineOptions, Options};
use iroh_blobs::store::fs::FsStore;
use iroh_blobs::{BlobFormat, Hash};
use std::path::{Path, PathBuf};

/// Хранилище блобов этого комплекта.
pub struct Store {
    fs: FsStore,
    dir: PathBuf,
}

/// Настройки хранилища: всё от крейта, кроме вкладывания, — его мы запрещаем целиком.
///
/// `NO_INLINE` это ровно `max_data_inlined = 0` и `max_outboard_inlined = 0`. Ноль, а не «поменьше»: любой порог больше нуля значит,
/// что файлы до этого размера ложатся в базу второй копией, а в папке выгрузки их десятки тысяч.
fn options(dir: &Path) -> Options {
    Options { inline: InlineOptions::NO_INLINE, ..Options::new(dir) }
}

/// Открыть (или создать) хранилище комплекта.
///
/// Асинхронна, в отличие от подписи в плане: открытие у крейта асинхронное, и притворяться тут нечем.
pub async fn open(kit: &Kit) -> anyhow::Result<Store> {
    let dir = kit.state_path("blobs");
    std::fs::create_dir_all(&dir)?;
    let fs = FsStore::load_with_opts(dir.join("blobs.db"), options(&dir)).await?;
    Ok(Store { fs, dir })
}

impl Store {
    /// Ввезти файл и получить его отпечаток — тот же, что стоит в описи (`folder::fingerprint`): адрес содержимого у хранилища это
    /// blake3, и опись считает им же.
    ///
    /// `TryReference` — файл остаётся на месте, в базу ложится ссылка на него. Метка временная (`temp_tag`) и бросается тут же:
    /// сборки мусора у нас нет (`gc: None`), защищать содержимое не от кого, а постоянная метка писала бы в базу строку на каждый
    /// файл каждого обмена — на шестидесяти семи тысячах файлов это рост базы без всякой надобности.
    pub async fn add(&self, path: &Path) -> anyhow::Result<Hash> {
        let opts = AddPathOptions { path: path.to_path_buf(), format: BlobFormat::Raw, mode: ImportMode::TryReference };
        let tag = self.fs.blobs().add_path_with_opts(opts).temp_tag().await?;
        Ok(tag.hash())
    }

    /// Положить содержимое по отпечатку в указанное место. Зовут это для ПРИНЯТОГО блоба: его байты уже в хранилище и уже проверены
    /// отпечатком на приёме.
    ///
    /// **Для блоба, ввезённого ссылкой, отдача ничего не проверяет** — замерено 7.12 на живом хранилище, и замер этот стоил красного
    /// теста: первая редакция этой докстроки уверяла, что отпечаток защитит сам. Нет: ввоз записал отпечаток в базу, а отдача читает
    /// файл с диска и копирует его, не пересчитывая. Поменяйте файл после ввоза — отдача пройдёт и отдаст НОВЫЕ байты под СТАРЫМ
    /// отпечатком, молча. Отсюда и `still` ниже: сторожим мы, как и предупреждал план.
    pub async fn put(&self, hash: Hash, dest: &Path) -> anyhow::Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        self.fs.blobs().export(hash, dest).await?;
        Ok(())
    }

    /// Каталог хранилища — для замера и для сноса.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Тот ли это ещё файл, что попал в опись, — спросить перед тем, как его отдавать.
///
/// **Сверяется РАЗМЕР, а не содержимое.** Пересчитать отпечаток значило бы пройти по тем же гигабайтам второй раз — ровно то, от чего
/// спека избавилась, оставив один отпечаток на обмен. А размер спрашивается у файловой системы за одно обращение, и человек,
/// сохранивший документ поверх, меняет его почти всегда.
///
/// **Второй пояс есть, и он надёжнее этого.** Байты едут проверяемым потоком: принимающая сторона знает ожидаемый отпечаток и
/// сходится с ним или отказывается — то есть подменённое содержимое одного размера не ляжет и там. Этот страж нужен, чтобы такой
/// случай кончался СЛОВАМИ на нашей стороне, а не отказом перевозки на чужой.
pub fn still(path: &Path, e: &crate::folder::Entry) -> anyhow::Result<()> {
    let now = std::fs::metadata(path)?.len();
    if now != e.size {
        anyhow::bail!("файл «{}» изменился, пока шёл обмен, — он поедет в следующий раз", e.path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit() -> Kit {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("store-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        Kit::at(d)
    }

    /// Сколько места занял каталог целиком.
    fn weight(dir: &Path) -> u64 {
        let mut out = 0;
        let mut v = Vec::new();
        common::integrity::walk(dir, common::integrity::Links::Refuse, &mut v).unwrap();
        for p in v {
            out += p.metadata().map(|m| m.len()).unwrap_or(0);
        }
        out
    }

    /// Лежит ли где-нибудь в каталоге содержимое файла.
    fn holds(dir: &Path, needle: &[u8]) -> bool {
        let mut v = Vec::new();
        common::integrity::walk(dir, common::integrity::Links::Refuse, &mut v).unwrap();
        v.iter().any(|p| std::fs::read(p).map(|b| b.windows(needle.len()).any(|w| w == needle)).unwrap_or(false))
    }

    /// **Второй копии файла нет — ни у большого, ни у мелкого.** Это и есть замер, обещанный спекой на первом же шаге работ.
    ///
    /// Мелкий файл проверяется НАРОЧНО: восемь мегабайт не влезли бы в базу и при умолчании крейта, то есть большой файл о пороге
    /// вкладывания не говорит ничего. А четыре килобайта при умолчании (16 КиБ) легли бы внутрь базы целиком — значит именно этот
    /// случай и падает, если кто-нибудь вернёт настройки крейта.
    ///
    /// Ищем не размер, а САМО содержимое: размер базы redb растёт страницами и о вкладывании врёт в обе стороны.
    #[tokio::test]
    async fn the_file_never_gets_a_second_copy() {
        let k = kit();
        let s = open(&k).await.unwrap();

        let small = k.state_path("мелкий.txt");
        let mark = "ЭТО-СОДЕРЖИМОЕ-ИСКАТЬ-В-ХРАНИЛИЩЕ".repeat(64);
        std::fs::write(&small, mark.as_bytes()).unwrap();
        let big = k.state_path("выгрузка.xml");
        std::fs::write(&big, vec![b'7'; 8 * 1024 * 1024]).unwrap();

        s.add(&small).await.unwrap();
        s.add(&big).await.unwrap();

        let (w, size) = (weight(s.dir()), std::fs::metadata(&big).unwrap().len());
        eprintln!("хранилище занимает {w} байт при ввезённых {} + 8 МиБ", mark.len());
        assert!(w < size, "каталог хранилища ({w}) должен быть меньше одной только выгрузки ({size})");
        assert!(
            !holds(s.dir(), mark.as_bytes()),
            "содержимое мелкого файла нашлось В ХРАНИЛИЩЕ: вкладывание включено, и каждая выгрузка ляжет второй копией"
        );
        std::fs::remove_dir_all(k.state()).ok();
    }

    /// **Файл изменился после описи — отказ словами, и сторожим его МЫ.**
    ///
    /// Первая редакция этого теста спрашивала хранилище: ввезти ссылкой, поменять файл, попросить отдать. Хранилище отдало — без
    /// отказа. Это и есть замер, который план предсказал словами «`TryReference` этого не стережёт сам»: ввоз записал отпечаток в
    /// базу, а отдача копирует файл с диска, не пересчитывая его. Поэтому страж свой, и спрашивает он размер — пересчёт отпечатка был
    /// бы вторым проходом по гигабайтам.
    #[tokio::test]
    async fn a_file_changed_after_the_listing_is_refused_not_served() {
        let k = kit();
        let folder = k.state_path("папка");
        std::fs::create_dir_all(&folder).unwrap();
        let src = folder.join("счёт.pdf");
        std::fs::write(&src, "%PDF-1.4 первое содержимое\n".as_bytes()).unwrap();

        let was = crate::folder::listing(&folder).unwrap();
        let e = &was.files[0];
        still(&src, e).expect("не тронутый файл отдавать можно");

        std::fs::write(&src, "%PDF-1.4 человек сохранил поверх, пока файл ехал\n".as_bytes()).unwrap();
        let no = still(&src, e).expect_err("изменившийся файл отдавать нельзя");
        let words = no.to_string();
        assert!(words.contains("изменился"), "отказ обязан сказать человеку, что случилось: «{words}»");
        assert!(words.contains("счёт.pdf"), "и назвать файл: «{words}»");
        std::fs::remove_dir_all(k.state()).ok();
    }
}
