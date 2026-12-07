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
    at(kit.state_path("blobs")).await
}

/// **Хранилище — СВОЁ НА КАЖДУЮ КАРТОЧКУ, и это не порядок ради порядка.**
///
/// Находка автоматической проверки безопасности 7.12: отдача блоба спрашивает карточку (её несёт наш кадр `FolderWant`), а ЧТО
/// именно просят, читает сама перевозка — то есть поток, допущенный по одной карточке, мог попросить содержимое из папки другой.
/// Угадать отпечаток нельзя (он выводится из содержимого, то есть известен только тому, у кого содержимое уже есть), но известный
/// файл проверить можно: «есть ли у вас вот этот документ» — и это ответ, которого сторона другой карточки не заслужила.
///
/// Разделение по карточке закрывает это без единой новой проверки: в хранилище карточки лежит только то, что ввозила она, и спросить
/// чужое попросту не из чего. Цена — своя база redb на карточку; карточек у человека единицы, а каталог хранилища сносим в любой
/// момент (источник правды — папка).
pub async fn for_card(kit: &Kit, card: &crate::cfg::CardId) -> anyhow::Result<Store> {
    // Имя — из отпечатка ключа, а не из ключа: ключ человек правит рукой в
    // `1c-connect.toml`, и подставлять его в имя файла значит пускать `..` в
    // путь (тот же довод, что у имени снимка, — `snapshot::pair_print`).
    let print = common::integrity::sha256_text(card.as_str());
    at(kit.state_path(&format!("blobs-{}", &print[..16]))).await
}

async fn at(dir: PathBuf) -> anyhow::Result<Store> {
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
    /// отпечатком, молча. Сторожим это мы, и сторожим там, где проход по файлу всё равно делается: `exchange::offer` ввозит то, что
    /// собирается отдать, и сверяет полученный отпечаток с описью. Второй меры (сверки размера) у этого вопроса нет нарочно.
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

    /// **Принять содержимое по уже открытому потоку канала.** Ни адреса, ни соединения тут нет нарочно: байты едут по тому же каналу,
    /// которым стороны уже разговаривают (решение спеки), а поток для них открывает обмен и помечает своим кадром.
    ///
    /// Проверка — не наша и неотключаемая: содержимое адресуется отпечатком, и принимающая сторона либо сходится с ним, либо
    /// отказывается. Поэтому «тихо не те байты» на этой дороге невозможны.
    pub async fn fetch<R, W>(&self, pair: iroh_blobs::get::StreamPair<R, W>, hash: Hash) -> anyhow::Result<()>
    where
        R: iroh_blobs::util::RecvStream + 'static,
        W: iroh_blobs::util::SendStream + 'static,
    {
        self.fs.remote().fetch(pair, hash).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    }

    /// **Отдать содержимое по просьбе той стороны.** Что именно просят, читает из потока сама перевозка: второй записи об этом у нас
    /// нет нарочно (`wire::Msg::FolderWant`, там довод).
    pub async fn give<R, W>(&self, id: u64, recv: R, send: W) -> Result<(), String>
    where
        R: iroh_blobs::util::RecvStream,
        W: iroh_blobs::util::SendStream,
    {
        let pair = iroh_blobs::provider::StreamPair::new(id, recv, send, iroh_blobs::provider::events::EventSender::DEFAULT);
        iroh_blobs::provider::handle_stream(pair, (*self.fs).clone()).await.map_err(|e| e.to_string())
    }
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
    async fn the_hash_a_file_gets_on_import_is_the_one_the_listing_named() {
        let k = kit();
        let folder = k.state_path("папка");
        std::fs::create_dir_all(&folder).unwrap();
        let src = folder.join("счёт.pdf");
        std::fs::write(&src, "%PDF-1.4 первое содержимое\n".as_bytes()).unwrap();
        let s = open(&k).await.unwrap();

        // Опись считает отпечаток своим проходом, хранилище — своим; сойтись
        // они обязаны до знака, иначе та сторона придёт за тем, чего у нас
        // нет. Это и есть шов между описью и перевозкой.
        let was = crate::folder::listing(&folder).unwrap();
        assert_eq!(s.add(&src).await.unwrap().to_string(), was.files[0].hash, "опись и хранилище зовут файл одним числом");

        // А файл, изменённый после описи, получает при ввозе ДРУГОЙ отпечаток
        // — и это ловит `exchange::offer`, которому незачем сверять размер
        // второй мерой.
        std::fs::write(&src, "%PDF-1.4 человек сохранил поверх, пока шёл обмен\n".as_bytes()).unwrap();
        assert_ne!(s.add(&src).await.unwrap().to_string(), was.files[0].hash, "изменившийся файл узнаётся по отпечатку");
        std::fs::remove_dir_all(k.state()).ok();
    }
}
