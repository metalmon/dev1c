//! Память разрешённых агентских клиентов.
//!
//! Гости живут не в книге зачислений (`enrolled::Book`): та отвечает на
//! вопрос «какой партнёр зачислен к какой карточке и какой стороной» и
//! ключуется карточкой, а у гостя карточки нет вовсе — он следует за
//! текущей базой. Вопрос здесь другой: «каким агентским клиентам я открыл
//! эту машину», и разные вопросы — разные памяти. Замысел целиком —
//! `docs/superpowers/specs/2026-12-07-agent-client-ticket-design.md`, раздел
//! «Список гостей».
//!
//! Карточки в записи нет и имени нет — оба нарочно (тот же раздел замысла).
//!
//! Формат файла, замок и перечитывание под замком на каждую правку — тем же
//! приёмом, что у `enrolled::Book`: другой `Guests`, живущий в соседнем
//! процессе (или в окне того же процесса) на тот же файл, мог дописать его
//! между нашим предыдущим чтением и этим вызовом, и доверять своему снимку в
//! памяти нельзя (докстрока `enrolled::Book`, круг починки 1, Important 4).
//!
//! Методы здесь принимают `&self`, а не `&mut self` — решение контроллера:
//! делиться одним `Guests` будут через `Arc` гостевая дверь, окно и дверь
//! командной строки одновременно, и снимка в памяти, который стоило бы
//! обновлять, здесь нет вовсе — каждый вопрос читает диск заново под замком.

use crate::single_instance;
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Имя файла в каталоге состояния — рядом с `enrolled.toml`, но свой: вопрос
/// другой, и смешивать их значило бы, что отзыв гостя рискует задеть книгу
/// зачислений.
const FILE: &str = "guests.toml";

/// Один разрешённый агентский клиент: ключ его узла и когда разрешили.
///
/// Ни карточки, ни имени — доводы в докстроке модуля.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    pub key: EndpointId,
    /// Unix-секунды момента, когда человек нажал «Разрешить».
    pub since: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct GuestsFile {
    #[serde(default)]
    guests: Vec<Guest>,
}

/// Хранилище: кому из агентских клиентов разрешено подключаться к этой
/// машине. Один файл на всё рабочее место — список один, а не по карточке
/// (докстрока модуля).
///
/// `Debug` — не для показа человеку: ручку на список держит заявка гостя
/// (`enroll::Pending::grants`), а она выводится целиком (довод — в её
/// докстроке).
#[derive(Debug)]
pub struct Guests {
    path: PathBuf,
}

impl Guests {
    /// Открывает файл состояния или заводит пустой список, если его ещё не
    /// было — нет файла значит никого ещё не пускали, а не беда.
    ///
    /// Читает файл сразу же (а не откладывает до первого вопроса): непонятный
    /// файл уходит в карантин тем же приёмом, что у книги зачислений
    /// (`load_raw`), и лучше узнать об этом при старте, чем на первом щелчке
    /// человека.
    pub fn open(state_dir: &Path) -> Result<Guests, String> {
        let guests = Guests { path: state_dir.join(FILE) };
        guests.read()?;
        Ok(guests)
    }

    /// Разрешает ключ. Повторное разрешение того же ключа заменяет старую
    /// запись, а не плодит вторую — у ключа на этой машине одно решение, а
    /// не история решений (тот же приём, что у `enrolled::Book::enroll`).
    pub fn allow(&self, key: EndpointId) -> Result<(), String> {
        let since = now_secs();
        self.mutate(move |data| {
            data.guests.retain(|g| g.key != key);
            data.guests.push(Guest { key, since });
        })
    }

    /// Разрешён ли этот ключ прямо сейчас — читает диск под замком, а не
    /// снимок в памяти (докстрока модуля). Отказ чтения читается как «нет»:
    /// вопрос о допуске ошибается в сторону запрета, не разрешения, но не
    /// молча — см. `read_or_log`.
    pub fn allowed(&self, key: EndpointId) -> bool {
        self.read_or_log().guests.iter().any(|g| g.key == key)
    }

    /// Тот же вопрос, но «НЕ ЗНАЮ» отличается от «нет» (Important 3 ревью всей
    /// работы).
    ///
    /// Для ДОПУСКА свёртка отказа чтения в «нет» верна и остаётся: занятый
    /// замок не повод впускать. Для СТОРОЖА ОТЗЫВА она неверна и дорого стоит:
    /// `guest::until_revoked` выходит на первом `false` и рубит живого гостя,
    /// — то есть полсекунды занятого замка (а замок этот берут такт сторожа на
    /// каждого гостя, тик окна и набранный `peers`) читались бы как «человек
    /// отобрал разрешение». Правдоподобно это настолько, что объясняет
    /// случайные обрывы на живом прогоне.
    ///
    /// Поэтому вопрос задаётся двумя разными подписями: кто ошибается в
    /// сторону запрета, зовёт `allowed`; кто обязан различать три ответа —
    /// зовёт этот.
    pub fn is_allowed(&self, key: EndpointId) -> Result<bool, String> {
        Ok(self.read()?.guests.iter().any(|g| g.key == key))
    }

    /// Все разрешённые ключи — для показа в списке у карточки. Отказ чтения
    /// здесь не беда показа: пустой список лучше, чем паника там, где человек
    /// просто открыл окно, — но не молча, см. `read_or_log`.
    pub fn all(&self) -> Vec<Guest> {
        self.read_or_log().guests
    }

    /// Тот же список, но с различимым «не знаю» — тем же доводом, что у
    /// `is_allowed` выше, и для того же разряда читателей: `guest::Door::needed`
    /// гасит дверь по ПУСТОМУ списку, и пустой от незнания погасил бы её вместе
    /// со всеми живыми гостями.
    pub fn list(&self) -> Result<Vec<Guest>, String> {
        Ok(self.read()?.guests)
    }

    /// Отзывает ключ. `false` — такого ключа не было, отзывать нечего.
    pub fn revoke(&self, key: EndpointId) -> Result<bool, String> {
        self.mutate(move |data| {
            let before = data.guests.len();
            data.guests.retain(|g| g.key != key);
            before != data.guests.len()
        })
    }

    /// Читает файл под замком — без записи, как `enrolled::Book::enrolled_to`.
    fn read(&self) -> Result<GuestsFile, String> {
        let _guard = lock(&self.path)?;
        load_raw(&self.path)
    }

    /// То же, что `read`, но для вопросов без `Result` в подписи
    /// (`allowed`, `all`): отказ сворачивается в пустой список, однако не
    /// молча (находка ревью, Important) — занятый замок или недоступный
    /// диск неотличимы тогда от «гостей нет» для того, кто читает
    /// результат, и журнал — единственное место, где разница видна. Тот же
    /// приём, что у `quarantine`: слово в поток ошибок, а не тихая замена.
    fn read_or_log(&self) -> GuestsFile {
        self.read().unwrap_or_else(|e| {
            eprintln!("{}: список гостей не прочитался ({e}) — показываю пустым", self.path.display());
            GuestsFile::default()
        })
    }

    /// Единственное место, которое меняет файл: берёт межпроцессный замок,
    /// перечитывает файл заново (а не доверяет какому-либо снимку — здесь его
    /// и нет), даёт вызывающему изменить свежие данные и пишет. Тот же приём
    /// и тот же довод, что у `enrolled::Book::mutate`.
    fn mutate<T>(&self, f: impl FnOnce(&mut GuestsFile) -> T) -> Result<T, String> {
        let _guard = lock(&self.path)?;
        let mut fresh = load_raw(&self.path)?;
        let result = f(&mut fresh);
        write_guests(&self.path, &fresh)?;
        Ok(result)
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs()
}

fn write_guests(path: &Path, data: &GuestsFile) -> Result<(), String> {
    let text = toml::to_string_pretty(data).map_err(|e| format!("гости не собрались в toml: {e}"))?;
    write_atomic(path, &text)
}

/// Читает файл в структуру или заводит пустую (файла нет — не беда, первый
/// запуск). Непонятный файл откладывается рядом (`quarantine`) — список
/// продолжает жить пустым, а не рушит запуск программы.
fn load_raw(path: &Path) -> Result<GuestsFile, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(data) => Ok(data),
            Err(e) => {
                quarantine(path, &text, &e.to_string());
                Ok(GuestsFile::default())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(GuestsFile::default()),
        Err(e) => Err(format!("не удалось прочитать {}: {e}", path.display())),
    }
}

/// Откладывает непонятный файл рядом и говорит об этом словами в журнал —
/// тот же приём, что у `enrolled::quarantine`.
fn quarantine(path: &Path, text: &str, why: &str) {
    let broken = path.with_extension("toml.broken");
    if std::fs::rename(path, &broken).is_err() {
        let _ = std::fs::write(&broken, text);
    }
    eprintln!("{}: файл гостей не разобрался ({why}) — отложен как {}, начинаю с пустого", path.display(), broken.display());
}

/// Путь файла межпроцессного замка — ОТДЕЛЬНЫЙ от `guests.toml`, по тому же
/// доводу, что у `enrolled::lock_path`.
fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("toml.lock")
}

/// Берёт межпроцессный замок с короткими повторами — тем же приёмом, что у
/// `enrolled::lock`.
fn lock(path: &Path) -> Result<single_instance::Guard, String> {
    let lock_path = lock_path(path);
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match single_instance::file_lock(&lock_path) {
            Ok(Some(guard)) => return Ok(guard),
            Ok(None) => {
                if Instant::now() >= deadline {
                    return Err(format!(
                        "Файл состояния занят другим процессом дольше полсекунды.\nПовторите действие.\nЕсли это повторяется, сообщите нам, \
                         назвав файл {}.",
                        lock_path.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(format!("не удалось взять замок {}: {e}", lock_path.display())),
        }
    }
}

/// Через временный файл и переименование — тем же приёмом, что у
/// `enrolled::write_atomic`.
#[cfg(unix)]
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("не удалось создать {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("toml.tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("не удалось записать {}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| format!("не удалось записать {}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("не удалось переименовать {} в {}: {e}", tmp.display(), path.display())
    })
}

#[cfg(not(unix))]
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("не удалось создать {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("не удалось записать {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("не удалось переименовать {} в {}: {e}", tmp.display(), path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("onec-guests-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn some_key() -> EndpointId {
        iroh::SecretKey::generate().public()
    }

    #[test]
    fn a_guest_is_allowed_listed_and_revoked_by_key() {
        let d = tmp();
        let g = Guests::open(&d).unwrap();
        let key = some_key();
        assert!(!g.allowed(key), "незнакомый ключ не разрешён");
        g.allow(key).unwrap();
        assert!(g.allowed(key));
        assert_eq!(g.all().len(), 1);
        assert!(g.revoke(key).unwrap(), "отзыв нашёл запись");
        assert!(!g.allowed(key), "после отзыва — не разрешён");
        assert!(!g.revoke(key).unwrap(), "второй отзыв говорит, что отзывать было нечего");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Important 3 ревью всей работы: **занятый замок — это «не знаю», а не
    /// «нет»**.
    ///
    /// Цена свёртки была такая: `guest::until_revoked` выходит на первом
    /// `false` и рубит ЖИВОГО гостя, а `Door::needed` на том же пустом списке
    /// гасит дверь вместе со всеми. Полсекунды занятого замка (его берут такт
    /// сторожа на каждого гостя, тик окна и набранный `peers`) читались бы как
    /// «человек отобрал разрешение».
    ///
    /// Замок держит ДРУГОЙ поток нарочно: на Windows это именованный мьютекс,
    /// и своему же потоку он достаётся повторно (мьютексы рекурсивны для
    /// владельца) — тест в одном потоке сторожил бы на Windows не то, что на
    /// Linux.
    #[test]
    fn an_occupied_lock_is_not_a_revocation() {
        let d = tmp();
        let key = some_key();
        let g = Guests::open(&d).unwrap();
        g.allow(key).unwrap();

        let (took, held) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let path = lock_path(&d.join(FILE));
        let keeper = std::thread::spawn(move || {
            let _guard = single_instance::file_lock(&path).unwrap().expect("замок был свободен");
            took.send(()).unwrap();
            let _ = wait.recv();
        });
        held.recv().unwrap();

        assert!(!g.allowed(key), "допуск ошибается в сторону запрета — и это верно, он так и задуман");
        assert!(g.is_allowed(key).is_err(), "а сторожу отзыва отвечается «не знаю», а не «нет»");
        assert!(g.list().is_err(), "и списку тоже: пустой от незнания погасил бы дверь вместе со всеми");

        let _ = release.send(());
        keeper.join().unwrap();
        assert!(g.is_allowed(key).unwrap(), "замок отпустили — ответ снова известен, и он прежний");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Без места в файле разрешение не переживёт перезапуск: второй `Guests`
    /// на тот же каталог — новый процесс или окно того же — обязан увидеть
    /// то же, что записал первый.
    #[test]
    fn an_allowed_guest_survives_a_restart() {
        let d = tmp();
        let key = some_key();
        let g = Guests::open(&d).unwrap();
        g.allow(key).unwrap();

        // Перезапуск: та же папка, другой объект.
        let again = Guests::open(&d).unwrap();
        assert!(again.allowed(key), "разрешение обязано пережить перезапуск");

        let _ = std::fs::remove_dir_all(&d);
    }
}
