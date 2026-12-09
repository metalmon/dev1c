//! Ключ карточки — личность агентского клиента на местной дороге.
//!
//! **Ключ, а не токен** (решение владельца 9.12): слова «токен» в этом
//! продукте нет ни на экране, ни в коде. И это свойство КАРТОЧКИ, а не
//! сеанса и не агента: у карточки он один, срока у него нет, а перевыпуск и
//! есть отзыв. Замысел целиком —
//! `docs/superpowers/specs/2026-12-09-local-access-design.md`, часть 2.
//!
//! **Почему своя память, а не книга зачислений.** `enrolled::Book` отвечает
//! на вопрос «какая СТОРОНА зачислена к какой карточке и каким боком», а
//! `guests::Guests` — «каким агентским клиентам я открыл эту машину по
//! гостевой двери». Здесь вопрос третий: «чей это ключ и выдан ли он» — ни
//! узла той стороны, ни решения человека в нём нет вовсе, а ритуала
//! разрешения у этой дороги нет по замыслу («кто знает ключ, тот и заходит»).
//! Разные вопросы — разные памяти; смешать их значило бы, что перевыпуск
//! ключа рискует задеть книгу допуска.
//!
//! **Секрета на диске нет.** Лежит sha256 от выданной строки — тем же
//! приёмом и по тому же доводу, что у `enrolled::IssuedTicket::fingerprint`:
//! хранящей стороне секрет не нужен, ей нужно уметь проверить
//! ПРЕДЪЯВЛЕННЫЙ, а это умеет отпечаток. Украсть файл бессмысленно: из
//! отпечатка строку не собрать обратно никак.
//!
//! **Формат файла, замок и перечитывание под замком на каждую правку** — тем
//! же приёмом, что у `guests::Guests`: тот же каталог состояния, тот же
//! `single_instance::file_lock` на отдельном файле замка, та же запись через
//! переименование. Методы принимают `&self` по той же причине: одним `Keys`
//! через `Arc` делятся слушатель агентского клиента и окно.
//!
//! **Кто это зовёт.** `card_of` — слушатель агентского клиента на каждый
//! запрос (`http::verdict`), `child_started` — он же при подъёме ребёнка по ключу
//! (`http::talk`); `forget` — удаление карточки
//! (`gui::save::access_follows_delete`, рядом с чисткой книги допуска и
//! партнёров: отпечаток, переживший карточку, называл бы клиенту карточку,
//! которой в настройках уже нет). `of` — снимок окна, на событиях и такте
//! (`gui::save::ensure_agent_key`: оттуда строка попадает в поле «Ключ для
//! агента», и первый ключ родится там же сам; **с отрисовки её не спрашивают
//! вовсе** — там диск под межпроцессным замком в главном потоке окна, довод
//! целиком у зовущей), `issue` — кнопка «Выдать новый ключ»
//! (`gui::panel::new_agent_key`). Ждёт своей задачи только `known` — задача 5
//! перед подъёмом слушателя в сеть; временных вызовов ради «чтобы не висело»
//! здесь нет нарочно.
//!
//! **Экземпляр один на процесс** — `shared` ниже, и довод у неё в докстроке:
//! строка ключа живёт в памяти того `Keys`, что её выдал, и двух таких памятей
//! быть не должно.

use crate::cfg::CardId;
use crate::single_instance;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Имя файла в каталоге состояния — рядом с `enrolled.toml` и `guests.toml`,
/// но свой: вопрос третий (докстрока модуля), и смешивать их значило бы, что
/// перевыпуск ключа рискует задеть книгу допуска.
const FILE: &str = "agentkey.toml";

/// Что остаётся на диске от выданного ключа.
///
/// Самой строки здесь нет и быть не может (докстрока модуля). `issued` и
/// `child_started` — unix-секунды, та же точность, с какой время хранит книга
/// зачислений (`enrolled::IssuedTicket::until`).
///
/// **`child_started` — «когда по ключу последний раз ПОДНИМАЛИ `mcp-1c`», а не
/// «когда последний раз приходил клиент»** (мелочь 1 ревью задачи 3). Имя
/// называет то, что есть: отметка ложится при подъёме ребёнка, а не на каждый
/// запрос — писать файл состояния на каждый вызов агента незачем, читателя у
/// той секунды нет ни одного. Прежнее имя `seen` обещало приход и тем лгало:
/// клиент, работающий третий час по уже поднятому ребёнку, не двигает её ни
/// разу. Прода у этого файла нет (заведён 9.12 этой же работой), поэтому
/// переименование — переименование, а не перенос.
///
/// `None` — по этому ключу ребёнка не поднимали ни разу: это «ни разу», а не
/// «давно», и выдумывать ему ноль значило бы сказать про 1970 год.
// `PartialEq` — для сравнения «а менять-то есть что» в `Keys::mutate`: без него правка писала бы файл и тогда, когда не изменила
// в нём ничего.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Row {
    card: CardId,
    fingerprint: String,
    issued: u64,
    #[serde(default)]
    child_started: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct KeysFile {
    #[serde(default)]
    keys: Vec<Row>,
}

/// Один `Keys` на процесс и на каталог состояния — и это ЕДИНСТВЕННЫЙ автор
/// выданных строк в программе.
///
/// Снимок одной строки держит ещё окно (`gui::Ui::agent_key`, довод там:
/// отрисовке на диск под замком ходить нельзя), но держит его ОДНОСТОРОННЕ:
/// пишет снимок только эта память, и никогда наоборот. Вторым автором он не
/// становится — выдать ключ он не может.
///
/// **Зачем он один** (находка 3 ревью задачи 2). Строка ключа живёт в памяти
/// того `Keys`, что её выдал (поле `issued`), и больше нигде: на диске —
/// только отпечаток. Завели бы окно и слушатель по своему экземпляру — и
/// первое же рождение ключа (`of` у карточки, которой ключа не выдавали)
/// случилось бы в памяти окна, а `forget` при удалении карточки вычистил бы
/// диск, не тронув память слушателя. Один экземпляр на процесс — один ответ на
/// вопрос «чей это ключ и что показать человеку».
///
/// **Каталогом, а не просто `OnceLock`**: прогон идёт в несколько потоков, и
/// каждый тест держит свой временный каталог состояния. Один экземпляр на
/// процесс без оглядки на каталог отдал бы второму тесту ключи первого.
pub fn shared(state_dir: &Path) -> Result<std::sync::Arc<Keys>, String> {
    static ALL: std::sync::OnceLock<Mutex<HashMap<PathBuf, std::sync::Arc<Keys>>>> = std::sync::OnceLock::new();
    let mut all = ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(keys) = all.get(state_dir) {
        return Ok(keys.clone());
    }
    let keys = std::sync::Arc::new(Keys::open(state_dir)?);
    all.insert(state_dir.to_path_buf(), keys.clone());
    Ok(keys)
}

/// Ключи карточек этого рабочего места — по одному на карточку.
pub struct Keys {
    path: PathBuf,
    /// Строки, выданные В ЭТОМ ЗАПУСКЕ, по карточке.
    ///
    /// **Почему они всё-таки в памяти.** Показать человеку ключ, которого у
    /// нас нет, нельзя, а отпечаток строкой не становится; значит выданную
    /// строку надо помнить ровно столько, сколько живёт процесс, выдавший
    /// её. Дальше памяти она не уходит: ни в файл, ни в журнал, ни в отчёт
    /// поддержки.
    ///
    /// **И почему перезапуск её не восстанавливает** (спека, 2.3): после
    /// перезапуска поле ключа в карточке пусто, и это не беда — «Выдать новый
    /// ключ» даёт новую строку. Выдавать её самим на каждом запуске было бы
    /// хуже молчания: перезапуск программы убивал бы ключ работающего
    /// клиента, ничего об этом не сказав.
    issued: Mutex<HashMap<CardId, String>>,
}

impl Keys {
    /// Открывает файл состояния или заводит пустой — нет файла значит ключей
    /// ещё не выдавали, а не беда.
    ///
    /// Читает сразу же, как `guests::Guests::open`: непонятный файл уходит в
    /// карантин, и лучше узнать об этом при старте, чем на первом щелчке
    /// человека.
    pub fn open(state_dir: &Path) -> Result<Keys, String> {
        let keys = Keys { path: state_dir.join(FILE), issued: Mutex::new(HashMap::new()) };
        keys.read()?;
        Ok(keys)
    }

    /// Выдаёт карточке новый ключ — и этим же отзывает прежний.
    ///
    /// **Одна запись, а не «погасить, потом выдать»** (тот же довод, что у
    /// `enrolled::Book::reissue`): между двумя записями может оборваться
    /// питание, и карточка осталась бы либо без ключа вовсе, либо с двумя
    /// живыми — второе ровно то, от чего перевыпуск и заводится.
    ///
    /// **В памяти строка появляется ПОСЛЕ удачной записи на диск.** Иначе
    /// окно показало бы ключ, которого проверка не узнает: отпечатка-то на
    /// диске нет.
    ///
    /// Случайность берётся готовым генератором ОС — тем же, каким заводится
    /// секрет кода подключения (`ticket::issue`) и ключ карточки
    /// (`CardId::fresh`). Отказ генератора — отказ СЛОВАМИ: выдать ключ,
    /// который угадывается, нельзя, а отката на время-и-счётчик здесь быть не
    /// может — это секрет, в отличие от ключа карточки.
    pub fn issue(&self, card: &CardId) -> Result<String, String> {
        let mut mine = self.remembered();
        self.write_fresh_key(card, &mut mine, false).map(|key| key.expect("замена ключа не отказывается: `only_if_absent` здесь ложь"))
    }

    /// Общее тело выдачи для `issue` и `of`: замок берётся ОДИН раз, и под
    /// ним происходит и решение, и запись.
    ///
    /// `only_if_absent` — чем эти два вызывающих и различаются: `issue`
    /// заменяет ключ всегда, `of` только рождает первый. Ответ `None` значит
    /// «ключ на диске уже есть, и он не наш» — его `of` превращает в «нечего
    /// показать».
    ///
    /// **Память этого запуска держится на всё время работы**, а не берётся
    /// дважды: иначе два спроса `of` на карточку без ключа (окно спрашивает её
    /// на каждом своём такте, `gui::save::ensure_agent_key`, а рядом ходит
    /// подкоманда) оба увидели бы «не выдан» и оба выдали бы. На диске
    /// остался бы второй, в памяти первый, и человек скопировал бы строку,
    /// которую слушатель отвергает. Проверка без удержания — это проверка
    /// прошлого, а не решение (находка 2 ревью задачи 2).
    fn write_fresh_key(&self, card: &CardId, mine: &mut HashMap<CardId, String>, only_if_absent: bool) -> Result<Option<String>, String> {
        use aes_gcm::aead::Generate;
        use zeroize::Zeroize;
        let mut bytes: [u8; 32] = Generate::try_generate().map_err(|e| format!("не удалось получить случайный ключ для агента: {e}"))?;
        let key = crate::ticket::b64::encode(&bytes);
        bytes.zeroize();
        let fingerprint = fingerprint(&key);
        let issued = now_secs();
        let owner = card.clone();
        let written = self.mutate(move |data| {
            if only_if_absent && data.keys.iter().any(|r| r.card == owner) {
                return false;
            }
            data.keys.retain(|r| r.card != owner);
            data.keys.push(Row { card: owner, fingerprint, issued, child_started: None });
            true
        })?;
        if !written {
            return Ok(None);
        }
        // Прежняя строка этой карточки затирается, а не роняется: она тот же
        // секрет, что и новая, и `ticket::issue` держит свой в `Zeroizing` по
        // тому же доводу (находка 5 ревью задачи 2).
        if let Some(mut old) = mine.insert(card.clone(), key.clone()) {
            old.zeroize();
        }
        Ok(Some(key))
    }

    /// Ключ карточки для показа — и рождение первого, если его не было никогда.
    ///
    /// **Один вход на вопрос «какой ключ показать»**, а не «спросить, есть
    /// ли, и выдать, если нет» на каждой поверхности: два таких места
    /// однажды разошлись бы, и карточка рождала бы второй ключ там, где
    /// кнопка выдала первый (главный разряд дефектов этого дерева).
    ///
    /// Три ответа, и все три верные:
    ///
    /// - строка, выданная в этом запуске, — её и показываем;
    /// - новорождённый ключ — отпечатка нет вовсе, значит этой карточке ключа
    ///   не выдавали никогда, и он появляется САМ, без действия человека
    ///   (спека, 2.1: «человеку не надо просить то, без чего дорога не
    ///   работает»);
    /// - `None` — отпечаток есть, а строки нет: ключ выдан прежним запуском
    ///   программы, и восстановить его нечем (поле в карточке тогда пусто —
    ///   спека, 2.3).
    ///
    /// **Порядок этих трёх — не вкус.** «Помню» впереди всего: иначе два
    /// спроса подряд в одном запуске дали бы две разные строки, и человек,
    /// скопировавший первую, потерял бы её на следующей же перерисовке
    /// карточки. А «не было никогда» впереди `None` затем, что рождение
    /// спрашивает диск, а не память: карточка, которой ключ выдал ДРУГОЙ
    /// процесс (окно, пока подкоманда спит), не должна получить второй.
    pub fn of(&self, card: &CardId) -> Result<Option<String>, String> {
        let mut mine = self.remembered();
        if let Some(key) = mine.get(card) {
            return Ok(Some(key.clone()));
        }
        self.write_fresh_key(card, &mut mine, true)
    }

    /// Выдан ли карточке ключ — то есть лежит ли на диске его отпечаток.
    ///
    /// **Не то же, что «есть ли что показать»**: после перезапуска отпечаток
    /// есть, а строки нет (`of` выше). Этот вопрос про ДОРОГУ: без выданного
    /// ключа слушателя в сеть поднимать нельзя (спека, 3.1), и спрашивает его
    /// задача 5.
    ///
    /// `Result`, а не `bool`: занятый замок — это «не знаю», а не «нет»
    /// (Important 3 ревью гостевой двери, `guests::is_allowed`). «Нет» здесь
    /// ведёт к словам «ключа не хватает», и говорить их из-за полусекундного
    /// совпадения с соседним процессом значило бы лгать человеку о состоянии
    /// его карточки.
    pub fn known(&self, card: &CardId) -> Result<bool, String> {
        Ok(self.read()?.keys.iter().any(|r| &r.card == card))
    }

    /// Чей это предъявленный ключ. `None` — ничей: либо такого не выдавали,
    /// либо его перевыпустили.
    ///
    /// **Различить эти два снаружи нечем нарочно**, и слова отказа у них одни
    /// (спека, 2.4): отказ не должен становиться способом перебирать чужие
    /// строки.
    ///
    /// `Result<Option<..>>`, а не `Option`: «книга не прочиталась» — НАША
    /// беда, и сворачивать её в «ключ не наш» нельзя (тот же довод, что у
    /// `enrolled::Book::verdict`). Разобрать их обратно по тексту отказа
    /// переживало бы ровно до первой правки формулировки.
    ///
    /// Читает диск под замком, а не снимок: решение о допуске по снимку не
    /// принимается никогда (`enrolled::Book::enrolled_to`). Пробелы по краям
    /// снимаются здесь — в алфавите записи (base64url) их нет, значит
    /// отрезать их безвредно, а приезжают они из поля, куда человек вставил
    /// строку из буфера обмена.
    ///
    /// Сравнение отпечатков — за постоянное время (`enrolled::constant_time_eq`).
    pub fn card_of(&self, presented: &str) -> Result<Option<CardId>, String> {
        let want = fingerprint(presented.trim());
        let data = self.read()?;
        Ok(data.keys.iter().find(|r| crate::enrolled::constant_time_eq(&r.fingerprint, &want)).map(|r| r.card.clone()))
    }

    /// Отмечает, что по ключу этой карточки ПОДНЯЛИ `mcp-1c`.
    ///
    /// **Имя говорит ровно это, и не больше** (мелочь 1 ревью задачи 3).
    /// Зовётся при подъёме ребёнка (`http::talk`), а не на каждый запрос:
    /// иначе каждый вызов агента писал бы файл состояния, а читателя у той
    /// секунды нет ни одного — ни окно, ни отчёт поддержки её не показывают.
    /// Прежде и метод, и поле звались `seen` и обещали «когда последний раз
    /// приходил клиент» — неправда: клиент, работающий третий час по уже
    /// поднятому ребёнку, отметку не двигает ни разу.
    ///
    /// На диске она затем, что по ней разбирают беду: ключ выдан, а ребёнка по
    /// нему не поднимали ни разу — это другая беда, чем «поднимали, но давно».
    ///
    /// Ключа у карточки нет — не беда и не отказ: отмечать нечего. Поднять
    /// ребёнка по ключу, которого нет, нельзя, так что этот случай значит
    /// только одно — ключ перевыпустили между подъёмом и отметкой.
    pub fn child_started(&self, card: &CardId) -> Result<(), String> {
        let now = now_secs();
        let card = card.clone();
        self.mutate(move |data| {
            if let Some(row) = data.keys.iter_mut().find(|r| r.card == card) {
                row.child_started = Some(now);
            }
        })
    }

    /// Карточку удалили — её ключ уходит вместе с ней.
    ///
    /// Остаться он не может: спросить о нём больше нечем (ключа карточки в
    /// настройках нет), а `card_of` по нему назвал бы карточку, которой уже
    /// не существует, — то есть хранилище утверждало бы то, чего нет (тот же
    /// довод, что у `enrolled::Book::forget`). Нет записи — не беда, забывать
    /// нечего.
    pub fn forget(&self, card: &CardId) -> Result<(), String> {
        // Память — ПЕРВОЙ, замок файла второй: порядок один на все дороги
        // (`of`, `issue`, здесь). Обратный порядок и был здесь до 9.12, а два
        // порядка на два замка — это взаимный захват, который ждёт только
        // второго потока: одна дорога держала бы память и просила файл, другая
        // держала бы файл и просила память.
        let mut mine = self.remembered();
        let owner = card.clone();
        self.mutate(move |data| data.keys.retain(|r| r.card != owner))?;
        if let Some(mut gone) = mine.remove(card) {
            use zeroize::Zeroize;
            gone.zeroize();
        }
        Ok(())
    }

    /// Строки этого запуска. **Берётся ВСЕГДА раньше замка файла** — один
    /// порядок на все дороги, иначе взаимный захват (см. `forget`).
    ///
    /// Отравленный замок — беда настолько своя, что
    /// отказывать по ней человеку не за что (тот же приём, что у
    /// `enroll::claim`): данные берутся из паники, и хуже уже не станет.
    fn remembered(&self) -> std::sync::MutexGuard<'_, HashMap<CardId, String>> {
        self.issued.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Читает файл под замком — без записи, как `guests::Guests::read`.
    fn read(&self) -> Result<KeysFile, String> {
        let _guard = lock(&self.path)?;
        load_raw(&self.path)
    }

    /// Единственное место, которое меняет файл: замок, свежее чтение, правка,
    /// запись через переименование. Тот же приём и тот же довод, что у
    /// `guests::Guests::mutate`: другой `Keys` в соседнем процессе на тот же
    /// файл мог дописать его между нашим предыдущим чтением и этим вызовом.
    ///
    /// **Менять нечего — не пишем** (ревью задачи 4). Правка отсюда зовётся и
    /// там, где обычный ответ «всё уже так»: спрос ключа у карточки, которой он
    /// давно выдан (`of` с `only_if_absent`), повторяется столько раз, сколько
    /// у окна тактов, и перезапись файла на каждый такт была бы диском без
    /// дела — и лишним шансом оборвать его на полпути. Сравнением, а не
    /// доверием зовущему: решает здесь то, что ВПРАВДУ легло бы в файл, и
    /// забыть сказать об этом негде.
    fn mutate<T>(&self, f: impl FnOnce(&mut KeysFile) -> T) -> Result<T, String> {
        let _guard = lock(&self.path)?;
        let mut fresh = load_raw(&self.path)?;
        let before = fresh.clone();
        let result = f(&mut fresh);
        if fresh != before {
            write_keys(&self.path, &fresh)?;
        }
        Ok(result)
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs()
}

/// sha256 от выданной строки — то, что лежит в файле вместо самой строки
/// (докстрока модуля).
///
/// Сам алгоритм — НЕ здесь: он один на оба хранилища секретов
/// (`enrolled::fingerprint`, находка 1 ревью задачи 2). Своё тело рядом было
/// побайтово тем же, и смена вида отпечатка в одном месте оставила бы второе
/// на старом — предъявленный ключ перестал бы узнаваться молча.
///
/// Здесь остаётся только политика: хэшируем САМУ СТРОКУ, а не байты, из
/// которых она сделана. У зачисления наоборот — секрет там тридцать два
/// байта, а печатная запись лишь его вид. Хэш от того, что предъявляют, не
/// требует разбирать предъявленное обратно в байты, то есть у негодной
/// строки нет второго, разборного, пути внутрь.
fn fingerprint(key: &str) -> String {
    crate::enrolled::fingerprint(key.as_bytes())
}

/// Тот же отпечаток — слушателю агентского клиента (`http::Children`): по нему
/// он узнаёт, что ключ карточки перевыпустили, и отпускает ребёнка прежнего.
///
/// Открыт ОТПЕЧАТОК, а не второй способ его считать: слушателю нужна ровно та
/// запись, которой ключи узнаются здесь, иначе перевыпуск перестал бы
/// отпускать ребёнка молча (главный разряд дефектов этого дерева). Держать
/// отпечаток в памяти безопасно — обратно в строку он не собирается никак.
pub(crate) fn fingerprint_of(key: &str) -> String {
    fingerprint(key.trim())
}

fn write_keys(path: &Path, data: &KeysFile) -> Result<(), String> {
    let text = toml::to_string_pretty(data).map_err(|e| format!("ключи карточек не собрались в toml: {e}"))?;
    write_atomic(path, &text)
}

/// Читает файл в структуру или заводит пустую (файла нет — не беда, первый
/// запуск). Непонятный файл откладывается рядом (`quarantine`) — память
/// продолжает жить пустой, а не рушит запуск программы.
fn load_raw(path: &Path) -> Result<KeysFile, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(data) => Ok(data),
            Err(e) => {
                quarantine(path, &text, &e.to_string());
                Ok(KeysFile::default())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(KeysFile::default()),
        Err(e) => Err(format!("не удалось прочитать {}: {e}", path.display())),
    }
}

/// Откладывает непонятный файл рядом и говорит об этом словами в журнал —
/// тот же приём, что у `guests::quarantine`. Вычищать из отложенной копии
/// нечего: секрета в этом файле нет ни в каком виде, ни в нынешнем образце,
/// ни в прежнем — прежнего у него не бывает, файл заводится этой работой.
fn quarantine(path: &Path, text: &str, why: &str) {
    let broken = path.with_extension("toml.broken");
    if std::fs::rename(path, &broken).is_err() {
        let _ = std::fs::write(&broken, text);
    }
    eprintln!("{}: файл ключей карточек не разобрался ({why}) — отложен как {}, начинаю с пустого", path.display(), broken.display());
}

/// Путь файла межпроцессного замка — ОТДЕЛЬНЫЙ от `agentkey.toml`, по тому же
/// доводу, что у `enrolled::lock_path`: запись заменяет файл переименованием,
/// и замок на самом файле держался бы за старый инод.
fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("toml.lock")
}

/// Берёт межпроцессный замок с короткими повторами — тем же приёмом, что у
/// `guests::lock` и `enrolled::lock`.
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
/// `guests::write_atomic` и `enrolled::write_atomic`.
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
        let d = std::env::temp_dir().join(format!("onec-agentkey-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Перевыпуск И ЕСТЬ отзыв (спека, 2.1): прежняя строка умирает в тот же
    /// миг, а не доживает рядом с новой.
    ///
    /// Иначе «Выдать новый ключ» — кнопка, которую нажимают как раз потому,
    /// что прежняя строка куда-то утекла, — оставляла бы утёкшую живой
    /// навсегда: срока у ключа нет вовсе, и умереть ему больше нечем.
    #[test]
    fn a_reissued_key_kills_the_previous_one() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "b1".into();

        let first = keys.issue(&card).unwrap();
        assert_eq!(keys.card_of(&first).unwrap(), Some(card.clone()), "выданный ключ узнаётся и называет свою карточку");

        let second = keys.issue(&card).unwrap();
        assert_ne!(first, second, "новый ключ — другая строка");
        assert_eq!(keys.card_of(&second).unwrap(), Some(card.clone()), "новый узнаётся");
        assert_eq!(keys.card_of(&first).unwrap(), None, "прежний не узнаётся больше: перевыпуск и есть отзыв");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Ключ одной карточки не годится вместо ключа другой, и перевыпуск у
    /// одной не трогает другую: ключ — свойство КАРТОЧКИ (решение владельца
    /// 9.12), а не рабочего места.
    #[test]
    fn each_card_has_its_own_key() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let (one, two): (CardId, CardId) = ("b1".into(), "b2".into());

        let first = keys.issue(&one).unwrap();
        let second = keys.issue(&two).unwrap();
        assert_eq!(keys.card_of(&first).unwrap(), Some(one.clone()));
        assert_eq!(keys.card_of(&second).unwrap(), Some(two.clone()));

        keys.issue(&one).unwrap();
        assert_eq!(keys.card_of(&second).unwrap(), Some(two), "перевыпуск у соседки чужой ключ не гасит");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Секрет на диск не кладётся (общее ограничение плана): в файле нет ни
    /// одной выданной строки, даже куском.
    ///
    /// Ищем подстрокой по всему файлу, а не по полю: поле можно переименовать
    /// или добавить второе, а вопрос тут один — не уехала ли строка на диск
    /// хоть каким-нибудь путём.
    #[test]
    fn the_key_itself_never_touches_the_disk() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let (one, two): (CardId, CardId) = ("b1".into(), "b2".into());
        let first = keys.issue(&one).unwrap();
        let second = keys.issue(&two).unwrap();
        keys.child_started(&one).unwrap();

        let text = std::fs::read_to_string(d.join(FILE)).unwrap();
        assert!(!text.contains(&first), "выданной строки в файле быть не может:\n{text}");
        assert!(!text.contains(&second), "и второй тоже:\n{text}");
        assert!(text.contains(&fingerprint(&first)), "а отпечаток в файле обязан быть — иначе проверять нечем");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Строки на диске нет, значит перезапуск её не восстанавливает (спека,
    /// 2.3) — но отпечаток переживает, и выданный ключ работает дальше.
    ///
    /// Эти две половины и есть вся цена отпечатка: клиент, которому строку
    /// уже отдали, продолжает работать, а поле в карточке пусто, и новую
    /// строку даёт только «Выдать новый ключ».
    #[test]
    fn a_restart_keeps_the_key_working_but_not_showable() {
        let d = tmp();
        let card: CardId = "b1".into();
        let key = Keys::open(&d).unwrap().issue(&card).unwrap();

        // Перезапуск: та же папка, другой объект.
        let again = Keys::open(&d).unwrap();
        assert_eq!(again.card_of(&key).unwrap(), Some(card.clone()), "выданный ключ обязан пережить перезапуск");
        assert!(again.known(&card).unwrap(), "и отпечаток его тоже");
        assert_eq!(again.of(&card).unwrap(), None, "а показать его больше нечем: строки на диске нет");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Первый ключ рождается САМ, при первом спросе, без действия человека
    /// (спека, 2.1): человеку не надо просить то, без чего дорога не работает.
    ///
    /// Спрос тут один — `of`, тот же, которым карточка берёт строку для показа
    /// (его докстрока и довод, почему вход один).
    #[test]
    fn the_first_key_is_born_with_the_card() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "b1".into();
        assert!(!keys.known(&card).unwrap(), "у новой карточки ключа ещё нет");

        let born = keys.of(&card).unwrap().expect("первый ключ рождается при первом спросе");
        assert!(keys.known(&card).unwrap(), "и остаётся выданным");
        assert_eq!(keys.card_of(&born).unwrap(), Some(card.clone()), "и работает сразу же");
        assert_eq!(keys.of(&card).unwrap(), Some(born), "второй спрос рождает не второй ключ, а тот же");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// **Спрос, которому нечего менять, файл не пишет** (ревью задачи 4).
    ///
    /// Случай этот не редкий, а постоянный: после перезапуска строки в памяти
    /// нет, а отпечаток на диске есть, и спрашивает ключ окно на каждом своём
    /// такте (`gui::save::ensure_agent_key`). Писал бы спрос файл — окно
    /// переписывало бы его раз в секунду, без дела и с лишним шансом оборвать
    /// запись на полпути.
    ///
    /// Проверяется отметкой времени файла, а не содержимым: содержимое и так
    /// совпало бы, а вопрос здесь — ХОДИЛИ ли писать.
    #[test]
    fn a_question_with_nothing_to_change_does_not_write_the_file() {
        let d = tmp();
        let card: CardId = "b1".into();
        let path = d.join(FILE);
        // Отпечаток на диске есть, а строки в памяти нет — ровно как после перезапуска программы.
        Keys::open(&d).unwrap().issue(&card).unwrap();
        let again = Keys::open(&d).unwrap();

        let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(past)).unwrap();
        drop(f);

        assert_eq!(again.of(&card).unwrap(), None, "показывать нечего — и менять в файле нечего");
        let touched = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(touched, past, "файл переписан там, где менять в нём было нечего");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// **Рождение не затирает ключ, выданный за нашей спиной.** Решение «есть
    /// ли ключ» и запись живут под ОДНИМ замком (`write_fresh_key`), а прежде
    /// `of` спрашивал `known`, отпускал замок и выдавал: два спроса на
    /// карточку без ключа — окно и второй процесс — оба получили бы «не
    /// выдан» и оба выдали бы. На диске остался бы второй ключ, в памяти
    /// первый, и человек скопировал бы строку, которую слушатель отвергает.
    ///
    /// Второй процесс здесь изображён честно: отдельный `Keys` на тот же
    /// каталог, как и бывает у окна с подкомандой.
    #[test]
    fn a_key_written_behind_our_back_is_not_overwritten_by_a_birth() {
        let d = tmp();
        let card: CardId = "race".into();
        let theirs = Keys::open(&d).unwrap();
        let ours = Keys::open(&d).unwrap();

        let written = theirs.issue(&card).unwrap();
        assert_eq!(ours.of(&card).unwrap(), None, "чужой ключ есть на диске — показывать нечего, а рождать нельзя");
        assert_eq!(ours.card_of(&written).unwrap(), Some(card.clone()), "и чужой ключ остался рабочим");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Удаление карточки уносит ключ и с диска, и из памяти ЭТОГО запуска.
    /// Память важна не меньше: строку держит живой процесс, и `of` после
    /// удаления вернул бы её карточке, которой нет.
    #[test]
    fn forgetting_a_card_clears_the_key_from_disk_and_from_memory() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "gone".into();
        let key = keys.issue(&card).unwrap();

        keys.forget(&card).unwrap();
        assert!(!keys.known(&card).unwrap(), "с диска ушёл");
        assert_eq!(keys.card_of(&key).unwrap(), None, "и больше никого не называет");
        let after = keys.of(&card).unwrap().expect("спрос на удалённую карточку рождает новый ключ, а не достаёт прежний");
        assert_ne!(after, key, "из памяти запуска прежняя строка тоже ушла");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Чужая строка — не наш ключ, и пустая тоже. Отказ один на оба случая
    /// (спека, 2.4): отказ не должен становиться способом перебирать чужие
    /// строки.
    #[test]
    fn a_stranger_string_belongs_to_no_card() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "b1".into();
        keys.issue(&card).unwrap();

        assert_eq!(keys.card_of("").unwrap(), None, "пустая строка — ничья");
        assert_eq!(keys.card_of("не-ключ-вовсе").unwrap(), None, "чужая строка — ничья");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Карточку удалили — её ключ уходит с ней, и прежняя строка больше не
    /// называет карточку, которой нет.
    #[test]
    fn a_forgotten_card_takes_its_key_along() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "b1".into();
        let key = keys.issue(&card).unwrap();

        keys.forget(&card).unwrap();
        assert_eq!(keys.card_of(&key).unwrap(), None, "ключ удалённой карточки не узнаётся");
        assert!(!keys.known(&card).unwrap(), "и отпечатка её на диске нет");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Занятый замок — это «не знаю», а не «нет» (Important 3 ревью гостевой
    /// двери, `guests::is_allowed`): «нет» здесь ведёт к словам «ключа не
    /// хватает» и к неподнятому слушателю, то есть полсекунды совпадения с
    /// соседним процессом читались бы как «ключа у карточки нет».
    ///
    /// Замок держит ДРУГОЙ поток нарочно: на Windows это именованный
    /// мьютекс, и своему же потоку он достаётся повторно.
    #[test]
    fn an_occupied_lock_is_not_an_answer() {
        let d = tmp();
        let keys = Keys::open(&d).unwrap();
        let card: CardId = "b1".into();
        let key = keys.issue(&card).unwrap();

        let (took, held) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let path = lock_path(&d.join(FILE));
        let keeper = std::thread::spawn(move || {
            let _guard = single_instance::file_lock(&path).unwrap().expect("замок был свободен");
            took.send(()).unwrap();
            let _ = wait.recv();
        });
        held.recv().unwrap();

        assert!(keys.known(&card).is_err(), "«выдан ли ключ» отвечается «не знаю», а не «нет»");
        assert!(keys.card_of(&key).is_err(), "и «чей это ключ» тоже: ничей и непрочитанное — разные беды");

        let _ = release.send(());
        keeper.join().unwrap();
        assert!(keys.known(&card).unwrap(), "замок отпустили — ответ снова известен, и он прежний");

        let _ = std::fs::remove_dir_all(&d);
    }
}
