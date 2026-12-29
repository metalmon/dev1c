use super::*;
// `use gpui_kit::*` в `mod.rs` затаскивает в область имя `test` (атрибут
// `#[gpui::test]`), и глоб перекрывает встроенный. Явный импорт возвращает
// обычный `#[test]`: одиночный импорт сильнее глоба.
use crate::cfg::{self, Connection};
use crate::gui::{Busy, Running, Which};
use crate::session::State;
use common::op::OpState;
use common::Phase;
use core::prelude::v1::test;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Каталог для «чужой» подложки — отдельной от `ui.kit.state()`, которую
/// возьмёт `store_for` внутри самого `save_host`. Два разных каталога — два
/// разных ключа `secret.key` (`Store::file`), и то, что сеяно одним, другой
/// действительно не откроет: не фокус с ручной подменой поля, а настоящая
/// непрочитанность, тем же приёмом, что у `cfg.rs`-тестов (`mine`/`theirs`).
/// Без этого разведения `write_checked`'s собственная проверка после записи
/// читала бы патч обратно ТЕМ ЖЕ ключом, каким его сеяли, — и находила бы
/// настоящий пароль там, где тест заявляет «чужая машина, не открыть».
fn foreign_store_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("onec-connect-foreign-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Задача 6 плана «Модель соединений», решение владельца 1: у документов
/// нет истории, затирание в чужой папке — молчаливая потеря файлов.
/// Вложенность, а не только совпадение, обязана отказать, и отказ называет
/// соединение-владельца папки, а не абстрактную «папку».
#[test]
fn save_host_refuses_a_project_folder_already_owned_by_another_connection() {
    in_app(|cx| {
        let mut other = ui_of(cx).cfg.current().clone();
        other.name = "Ромашка".into();
        other.base_path = "C:\\Bases\\Ромашка".into();
        other.project = "C:\\proj\\Ромашка".into();
        ui_of(cx).cfg.connections.push(other);
        let mut host = ui_of(cx).cfg.current().clone();
        host.project = "C:\\proj\\Ромашка\\src".into(); // внутри чужой папки
        let err = save_host(cx, host).unwrap_err();
        // Внутри ОДНОЙ фразы человеку — одно слово про одну сущность (находка 4
        // ревью всей ветки: хвост этой фразы был взят из словаря модели, а на
        // экране человек видит карточки, и обе половины фразы уже так его и
        // зовут).
        assert!(err.contains("Ромашка") && err.contains("Buh") && err.contains("папка принадлежит одной карточке"), "{err}");
    });
}

/// Симметрия с `cfg::validate` (урок задачи 5, круг починки 1 — там же её
/// забыли перенести в модель): пустая папка не конфликтует ни с чем, её
/// ещё не выбрали, и `folder_conflict_owner` обязан молчать так же, как
/// правило в модели.
#[test]
fn save_host_with_an_empty_project_does_not_conflict_with_anyone() {
    in_app(|cx| {
        let mut other = ui_of(cx).cfg.current().clone();
        other.name = "Ромашка".into();
        other.base_path = "C:\\Bases\\Ромашка".into();
        other.project = String::new();
        ui_of(cx).cfg.connections.push(other);
        let mut host = ui_of(cx).cfg.current().clone();
        host.project = String::new();
        save_host(cx, host).unwrap();
    });
}

/// **«Сохранить» прав доступа не трогает вовсе** — и обнулить их больше нечем (задача 4б-3).
///
/// Прежде профиль был полем карточки, форма собирала его пустым, и без переноса «Сохранить» молча сужало или расширяло набор
/// инструментов (находка автоматического ревью безопасности круга 1/5 задачи 9). Теперь набор живёт в книге рёбер, и запись
/// карточки её не касается ни одним байтом: проба меряет именно это — выданные права переживают «Сохранить» нетронутыми.
#[test]
fn save_host_does_not_touch_the_granted_rights() {
    in_app(|cx| {
        set_profile(cx, "Buh", "developer").expect("права выданы щелчком по профилю");
        let granted = ui_of(cx).allowed.clone();
        assert_eq!(granted, crate::access::Profile::Developer.abilities().expect("состав"), "выдано ровно то, что выбрали");

        let host = ui_of(cx).cfg.current().clone();
        save_host(cx, host).unwrap();

        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.current().id();
        assert_eq!(crate::access::granted_here(&state, &card).unwrap(), granted, "запись карточки прав не обнуляет и не сужает");
    });
}

#[test]
fn carried_base_url_keeps_an_override_and_follows_the_default() {
    // Поля «Адрес публикации» в окне нет: умолчание идёт за каталогом
    // базы, а правка в toml переживает смену базы.
    let mut saved =
        Connection { base_path: "C:\\Bases\\Buh".into(), base_url: cfg::derived_base_url("C:\\Bases\\Buh"), ..Connection::default() };
    assert_eq!(carried_base_url(&saved, "C:\\Bases\\Torg"), "http://localhost/Torg/hs/mcp-1c");
    saved.base_url = "http://localhost:8081/InfoBase/hs/mcp-1c".into();
    assert_eq!(carried_base_url(&saved, "C:\\Bases\\Torg"), "http://localhost:8081/InfoBase/hs/mcp-1c");
    saved.base_url = String::new();
    assert_eq!(carried_base_url(&saved, "C:\\Bases\\Torg"), "http://localhost/Torg/hs/mcp-1c");
}

/// `install` записывает выведенный каталог выгрузки в toml — и записанное
/// умолчание обязано и дальше идти за каталогом проекта, иначе смена
/// проекта оставила бы выгрузку в старом месте. Свой каталог не трогаем.
#[test]
fn carried_dump_follows_the_project_unless_it_was_chosen_by_hand() {
    let new = cfg::derived_dump("C:\\proj\\Torg");
    let mut saved = Connection { project: "C:\\proj\\Buh".into(), dump: cfg::derived_dump("C:\\proj\\Buh"), ..Connection::default() };
    assert_eq!(carried_dump(&saved, "C:\\proj\\Torg"), new);
    saved.dump = "D:\\dump".into();
    assert_eq!(carried_dump(&saved, "C:\\proj\\Torg"), "D:\\dump");
    // Пустое поле остаётся пустым: умолчание и так считается при чтении.
    saved.dump = String::new();
    assert_eq!(carried_dump(&saved, "C:\\proj\\Torg"), "");
}

/// Каталог состояния для тестов, которым улаживание порта
/// (`ops_host::settle_chosen_ports`) нужно НАСТОЯЩИМ, а не пустышкой
/// (находка 8 ревью круга 3). Ставится потоко-локально, переменные среды не
/// трогаются — это жёсткий запрет владельца.
fn state_dir_for(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("onec-connect-save-state-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

// Теста «подбор порта сдвинулся, а строка переезда порта не называет» здесь больше нет (10.11): `moved_lines` берёт КАРТОЧКУ, а
// доставшийся порт живёт вне карточки (`Cfg::resolved_http_port`) — подать его этой функции на вход теперь нельзя вовсе, и тест, который
// не может стать красным, только обещал проверку. То, что строка не называет портов, стережёт
// `every_move_gets_a_line_including_the_branch_but_not_the_port` ниже — на том же входе, какой функция и получает.

/// Находка 5 ревью круга 3: неудавшееся «Сохранить» не двигает запомненный
/// порт. Прежде улаживание стояло ДО `validate()`/`write_checked` — человек
/// менял рабочее место и заодно портил поле, запись не проходила, toml
/// оставался прежним, а `ports.state` уже уезжал на предпочтение, которого в
/// файле человека нет.
#[test]
fn a_refused_save_does_not_remember_a_new_port() {
    in_app(|cx| {
        let dir = state_dir_for("refused-save");
        ui_of(cx).cfg.current_mut().http_port = Some(cfg::derived_http_port());
        let mut host = ui_of(cx).cfg.current().clone();
        host.base_path = "C:\\Bases\\..\\Buh".into(); // `validate()` на этом откажет // `validate()` на этом откажет
        let err = crate::ops_host::with_state_dir_for_test(&dir, || save_host(cx, host)).unwrap_err();
        assert!(!err.is_empty());
        assert!(!dir.join("ports.state").exists(), "настройки не записаны — запоминать выбор не за что");
    });
}

/// Та же ловушка на живом «Сохранить»: записанный выведенный каталог
/// выгрузки переезжает вместе с каталогом проекта.
#[test]
fn saving_a_new_project_moves_a_derived_dump_with_it() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().project = "C:\\proj\\Buh".into();
        ui_of(cx).cfg.current_mut().dump = cfg::derived_dump("C:\\proj\\Buh");
        let mut host = ui_of(cx).cfg.current().clone();
        host.project = "C:\\proj\\Torg".into();
        save_host(cx, host).unwrap();
        assert_eq!(ui_of(cx).cfg.current().dump, cfg::derived_dump("C:\\proj\\Torg"));
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains(&format!("dump = {:?}", cfg::derived_dump("C:\\proj\\Torg"))), "{text}");
        // И переезд назван, а не сделан молча.
        assert!(journal_lines(cx).iter().any(|l| l.text.contains("переехал каталог выгрузки")), "{:?}", journal_lines(cx));
    });
}

/// Правило одно на все переезды: о каждом — строка. За рабочим местом едут
/// только ветка и origin (с задачи 6 — порты и порт публикации больше не
/// едут, это константы); за каталогом проекта — каталог выгрузки; ничего не
/// менялось — строк нет.
#[test]
fn every_move_gets_a_line_including_the_branch_but_not_the_port() {
    let old = Connection {
        project: "C:\\proj\\Buh".into(),
        dump: cfg::derived_dump("C:\\proj\\Buh"),
        http_port: Some(cfg::derived_http_port()),
        ..Connection::default()
    };
    assert!(moved_lines(&old, &old).is_empty());

    let mut moved_project = old.clone();
    moved_project.project = "C:\\proj\\Torg".into();
    moved_project.dump = carried_dump(&old, "C:\\proj\\Torg");
    let lines = moved_lines(&old, &moved_project);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&cfg::derived_dump("C:\\proj\\Torg")), "{lines:?}");

    // Свой каталог выгрузки не переезжает — и строки про него нет.
    let mut own = old.clone();
    own.dump = "D:\\dump".into();
    let mut own_new = own.clone();
    own_new.project = "C:\\proj\\Torg".into();
    own_new.dump = carried_dump(&own, "C:\\proj\\Torg");
    assert!(moved_lines(&own, &own_new).is_empty());
}

/// Круг починки 1, находка B: «Сохранить» правит ТЕКУЩЕЕ соединение, а не
/// подменяет собой весь список. `cfg`, собранная из полей формы, несёт одно
/// соединение, и прежнее `ui.cfg = cfg` стирало человеку все остальные
/// карточки — в памяти окна, молча. Диск этим не лечится и не должен:
/// `render` печатает одну секцию `[host]` без имени и без `current`, запись
/// списка целиком — задача 4.
#[test]
fn saving_edits_the_current_connection_and_keeps_the_others() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        let current_name = ui_of(cx).cfg.current().name.clone();
        let mut host = ui_of(cx).cfg.current().clone();
        host.db_user = "mcp".into();
        save_host(cx, host).unwrap();
        assert_eq!(ui_of(cx).cfg.connections.len(), 2, "второе соединение переживает сохранение");
        assert_eq!(ui_of(cx).cfg.current, current_name, "текущим осталось то же соединение");
        assert_eq!(ui_of(cx).cfg.current().db_user, "mcp", "правка доехала до текущего");
        let other = ui_of(cx).cfg.connections.iter().find(|c| c.name == "Ромашка").expect("соседняя карточка на месте");
        assert_eq!(other.base_path, "C:\\Bases\\Ромашка", "и её поля не тронуты");
    });
}

/// Задача 5 плана «Модель соединений», решение владельца 8: учебная лицензия
/// 1С даёт ОДИН сеанс на базу, и вторая карточка к той же базе получила бы
/// отказ ПЛАТФОРМЫ, не нашей программы — человек не понял бы, откуда беда.
/// Отказ здесь сверяет правку с СОСЕДНИМИ карточками `ui.cfg` отдельно от
/// `validate()` и называет имя уже СУЩЕСТВУЮЩЕЙ карточки, а не той, что
/// сохраняют, — и говорит это словами ОКНА («карточка»), а не модели
/// («соединение»): с задачи 10 `validate()` внутри `save_host` видит весь
/// список и тот же запрет ловит сама, но на своём языке. Разница
/// в написании — только хвостовой разделитель, без смены регистра: тест
/// обязан проходить и на Linux.
#[test]
fn saving_to_a_base_another_card_already_holds_is_refused_by_its_name() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        let before = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).ok();
        let mut host = ui_of(cx).cfg.current().clone();
        host.base_path = "C:\\Bases\\Ромашка\\".into();
        let err = save_host(cx, host).unwrap_err();
        assert!(err.contains("Ромашка"), "отказ называет имя уже занявшей базу карточки: {err}");
        assert_eq!(std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).ok(), before, "файл не тронут");
    });
}

#[test]
fn saving_a_new_base_restarts_the_session_and_writes_one_journal_line() {
    in_app(|cx| {
        // "webserver": ensure_publication_now (зовётся теперь и отсюда) не
        // должна трогать настоящий httpd/1cv8 этой машины — тест про
        // перезапуск сеанса, не про публикацию.
        ui_of(cx).cfg.current_mut().publication = "webserver".into();
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let gen_before = conn(cx).session_gen;
        let log_before = journal_lines(cx).len();
        let mut host = ui_of(cx).cfg.current().clone();
        host.base_path = "C:\\Bases\\Other".into();
        save_host(cx, host).unwrap();
        assert_eq!(conn(cx).session_gen, gen_before + 1, "сеанс перезапущен один раз");
        let new_lines = &journal_lines(cx)[log_before..];
        assert_eq!(new_lines.len(), 1, "{new_lines:?}");
        assert_eq!(new_lines[0].text, "Доступ к 1С перезапущен: база C:\\Bases\\Other");
        assert!(conn(cx).session.is_some());
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

#[test]
fn saving_a_new_base_in_local_mode_keeps_the_session_and_does_not_restart() {
    in_app(|cx| {
        // Блокирующая находка целостного ревью: раньше «Сохранить» рвало
        // слушатели и принятые соединения в локальном режиме, и человеку
        // приходилось переподключать два сервера в Zed руками. Спека прямо
        // требует, чтобы это было незаметно: слушатели не трогаются, сеанс
        // не перезапускается, следующий вызов уходит в новую базу через
        // `Session::update_cfg`.
        ui_of(cx).cfg.current_mut().mode = "local".into();
        ui_of(cx).cfg.current_mut().publication = "webserver".into();
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let gen_before = conn(cx).session_gen;
        let log_before = journal_lines(cx).len();
        let mut host = ui_of(cx).cfg.current().clone();
        host.base_path = "C:\\Bases\\Other".into();
        save_host(cx, host).unwrap();
        assert_eq!(conn(cx).session_gen, gen_before, "сеанс не перезапущен");
        let new_lines = &journal_lines(cx)[log_before..];
        assert_eq!(new_lines.len(), 1, "{new_lines:?}");
        assert_eq!(new_lines[0].text, "Доступ к 1С: параметры обновлены, база C:\\Bases\\Other");
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

#[test]
fn saving_unchanged_fields_does_not_restart_a_live_session() {
    in_app(|cx| {
        // Смена режима в трее меняет `cfg.current().mode` и зовёт `save_host`
        // напрямую (не через панель), не трогая поля, которые показывает
        // окно — `tray::on_menu` перезапускает сеанс сама следом, отдельным
        // путём; лишнего перезапуска (и лишней строки «MCP перезапущены») на
        // стороне `save_host` здесь быть не должно.
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let gen_before = conn(cx).session_gen;
        let log_before = journal_lines(cx).len();
        let mut host = ui_of(cx).cfg.current().clone();
        host.mode = "local".into();
        save_host(cx, host).unwrap();
        assert_eq!(conn(cx).session_gen, gen_before);
        assert_eq!(journal_lines(cx).len(), log_before);
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

#[test]
fn save_host_without_a_live_session_writes_no_restart_line() {
    in_app(|cx| {
        // Поднятого сеанса нет — перезаписать toml, и всё; журнал не трогаем.
        // "webserver": ensure_publication_now не должна трогать настоящий
        // httpd/1cv8 этой машины.
        ui_of(cx).cfg.current_mut().publication = "webserver".into();
        let log_before = journal_lines(cx).len();
        let mut host = ui_of(cx).cfg.current().clone();
        host.base_path = "C:\\Bases\\Other".into();
        save_host(cx, host).unwrap();
        assert_eq!(journal_lines(cx).len(), log_before);
    });
}

/// «Сохранить», убирающее холодное условие на живом обслуживании,
/// спрашивает тем же диалогом, что и смена базы. Живого замка здесь нет
/// (в каталоге теста не разложены ни инструменты, ни платформа), поэтому
/// проверяется та же пара, что работает в окне: `cold_gate` на новых
/// полях и `locks_gate` поверх неё.
/// Запись параметров не поднимает HTTP-сервис базы, пока никто не
/// обслуживает. Заказчик 2026-10-21: «сохранил — в журнале сообщение об
/// успешном поднятии http сервера, хотя я даже не пытался включить MCP».
/// Смена базы при выключенных MCP — не повод делать работу, которой не
/// просили, и тем более объявлять её успехом.
#[test]
fn saving_does_not_raise_the_publication_while_nobody_serves() {
    assert!(!republish_after_save(true, false), "MCP выключены — публикацию не трогаем");
    assert!(republish_after_save(true, true), "обслуживаем — сервис обязан смотреть на новую базу");
    assert!(!republish_after_save(false, true), "база та же — поднимать нечего");
}

#[test]
fn saving_away_a_cold_condition_asks_first() {
    in_app(|cx| {
        use crate::gui::gate::cold_gate;
        let v8 = std::path::Path::new("1cv8.exe");
        let tools = OpState::Done("vrunner 3.0.2".into());
        let before = crate::cfg::filled_for_test();
        let mut after = crate::cfg::filled_for_test();
        after.current_mut().db_user = String::new();
        let gate_before = cold_gate(&before, true, true, &tools, Ok(v8), true, &crate::licence::State::Valid);
        let gate_after = cold_gate(&after, true, true, &tools, Ok(v8), true, &crate::licence::State::Valid);
        assert_eq!(gate_before, None, "до правки включать было можно");
        let why = locks_gate(gate_before.as_deref(), gate_after.clone(), true).expect("вопрос обязателен");
        assert!(why.contains("пользователь базы"), "{why}");
        // Обслуживания нет — гасить нечего, вопрос не задаём.
        assert_eq!(locks_gate(gate_before.as_deref(), gate_after.clone(), false), None);
        // Заперто и до правки — тоже молчим: обслуживание уже погашено.
        assert_eq!(locks_gate(Some("в комплекте нет mcp-1c"), gate_after.clone(), true), None);
        // Правка ничего не убрала — обычное «Сохранить» без вопроса.
        assert_eq!(locks_gate(gate_before.as_deref(), None, true), None);
        // Диалог называет последствие, а не одно «Сохранить?».
        let (message, detail) = confirm_gate_text(&why);
        assert!(message.contains("доступ к 1С выключится"), "{message}");
        assert!(detail.contains("пользователь базы"), "{detail}");

        // И то же через настоящий вход окна. Поле берём такое, которого нет в
        // списке «сменилась ли база» (`database_changed`), иначе вопрос
        // пришёл бы по старому поводу и ничего бы не доказал.
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        conn_of(cx, |d| d.gate = None);
        let host = ui_of(cx).cfg.current().clone();
        assert!(
            save_needs_confirm(cx.global::<Ui>(), conn(cx), &host),
            "туннель без адреса среды — обслуживание погаснет, вопрос обязателен"
        );
        conn_of(cx, |d| d.gate = Some("в комплекте нет mcp-1c".into()));
        assert!(!save_needs_confirm(cx.global::<Ui>(), conn(cx), &host), "замок заперт и так — гасить нечего");
        let _ = conn_of(cx, |d| d.session.take()).map(|s| s.stop());
    });
}

/// Проводка гашения: «Сохранить», убравшее холодное условие, снимает флаг,
/// переводит карточку в «выключено» и пишет строку. Без последнего человек
/// видел бы зелёное «MCP включены» и переключатель, который нарисован
/// включённым, но на щелчок не отвечает (находка ревью).
#[test]
fn saving_away_a_cold_condition_douses_the_card_too() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().mode = "local".into();
        ui_of(cx).cfg.current_mut().publication = "webserver".into();
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        conn_of(cx, |d| d.link = State::Up { since: Instant::now() });
        // До правки замок был открыт — тот самый случай, ради которого
        // «Сохранить» и спрашивает подтверждение (в каталоге теста он заперт
        // сам по себе, поэтому состояние задаём явно).
        conn_of(cx, |d| d.gate = None);
        let log_before = journal_lines(cx).len();
        let mut host = ui_of(cx).cfg.current().clone();
        host.db_user = String::new();
        save_host(cx, host).unwrap();
        assert!(conn(cx).gate.is_some(), "после правки условие пропало");
        assert!(!ui_of(cx).enabled.load(Ordering::Relaxed), "обслуживание погашено");
        assert_eq!(conn(cx).link, State::Off, "карточка и переключатель обязаны показать «выключено»");
        // Строка про гашение ровно одна (про обновлённые параметры рядом —
        // своя и законная: это другое событие).
        let lines = journal_lines(cx);
        let doused: Vec<&Stamped> = lines[log_before..].iter().filter(|l| l.text.starts_with("Доступ к 1С выключен:")).collect();
        // Какое именно условие назовёт строка, решает порядок `cold_gate`, а в
        // каталоге теста не выполнено сразу несколько — здесь проверяется сам
        // факт гашения со строкой, а список условий стережёт `gate::tests`.
        assert_eq!(doused.len(), 1, "{:?}", &journal_lines(cx)[log_before..]);
        let _ = conn_of(cx, |d| d.session.take()).map(|s| s.stop());
    });
}

#[test]
fn save_needs_confirm_only_when_all_three_hold() {
    in_app(|cx| {
        // Три условия сразу: база меняется, MCP включены, сеанс жив —
        // вопрос нужен.
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        assert!(ui_of(cx).enabled.load(Ordering::Relaxed), "фикстура заводит флаг включённым");
        let mut new_base = ui_of(cx).cfg.current().clone();
        new_base.base_path = "C:\\Bases\\Other".into();
        assert!(save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_base));
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

/// Ядро шага 5 (задача 6): два потребителя одного вопроса «что считать
/// сменой базы», и у них разные списки не по ошибке, а по решению — без
/// этого теста следующая правка сольёт `descriptor_changed` и
/// `database_changed` обратно незаметно (ревью задачи 6, Important 2).
/// Смена пароля или логина — смена базы для человека и для сеанса
/// (`database_changed`, вопрос `save_question`/перезапуск), но не для
/// дескриптора публикации (`descriptor_changed`, `publication::vrd`): с
/// задачи 6 он пароль и логин не несёт вовсе, и переподнимать публикацию
/// ради них незачем. Путь базы — единственное поле, на которое согласны
/// оба списка.
#[test]
fn descriptor_changed_ignores_credentials_but_database_changed_does_not() {
    let base = Connection {
        base_path: "C:\\Bases\\Buh".into(),
        db_user: "Администратор".into(),
        db_password: "секрет".into(),
        ..Connection::default()
    };

    let mut password_only = base.clone();
    password_only.db_password = "новый-пароль".into();
    assert!(database_changed(&password_only, &base), "смена пароля — смена базы для вопроса человеку и сеанса");
    assert!(!descriptor_changed(&password_only, &base), "дескриптор пароль не несёт — переподнимать публикацию незачем");

    let mut user_only = base.clone();
    user_only.db_user = "Другой".into();
    assert!(database_changed(&user_only, &base));
    assert!(!descriptor_changed(&user_only, &base));

    let mut path_changed = base.clone();
    path_changed.base_path = "C:\\Bases\\Other".into();
    assert!(database_changed(&path_changed, &base));
    assert!(descriptor_changed(&path_changed, &base), "путь базы — то единственное, что дескриптор несёт");
}

/// Та же смена пароля через настоящий вход окна: `save_needs_confirm`
/// (вопрос человеку) завязан на `database_changed`, не на `descriptor_changed`
/// — смена одного пароля обязана спросить то же самое, что и смена пути.
#[test]
fn save_needs_confirm_fires_on_a_password_only_change_too() {
    in_app(|cx| {
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let mut new_password = ui_of(cx).cfg.current().clone();
        new_password.db_password = "другой-пароль".into();
        assert!(save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_password));
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

#[test]
fn save_needs_confirm_is_false_on_each_near_miss() {
    in_app(|cx| {
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let mut new_base = ui_of(cx).cfg.current().clone();
        new_base.base_path = "C:\\Bases\\Other".into();

        // Промах 1: MCP выключены.
        ui_of(cx).enabled.store(false, Ordering::Relaxed);
        assert!(!save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_base));
        ui_of(cx).enabled.store(true, Ordering::Relaxed);

        // Промах 2: база та же, поменялось другое поле — оно не входит в
        // список, что решает «изменилась ли база» (`database_changed`).
        let mut other_field = ui_of(cx).cfg.current().clone();
        other_field.project = "D:\\other\\proj".into();
        assert!(!save_needs_confirm(cx.global::<Ui>(), conn(cx), &other_field));

        // Промах 3: сеанса нет.
        let session = conn_of(cx, |d| d.session.take()).unwrap();
        assert!(!save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_base));
        let _ = session.stop();
    });
}

#[test]
fn declining_the_confirmation_leaves_the_toml_untouched() {
    in_app(|cx| {
        // Пока вопрос не задан и не отвечен «да», «Сохранить» не должен
        // звать `save_host` вовсе — отказ ничего не пишет, поля окна
        // остаются как человек их оставил (сюда это проверяется тем, что
        // toml не тронут без явного вызова `save_host`).
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let before = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).ok();
        let mut new_base = ui_of(cx).cfg.current().clone();
        new_base.base_path = "C:\\Bases\\Other".into();
        assert!(save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_base), "сценарий должен требовать вопрос");
        // Отказ = не позвать save_host; toml как был.
        assert_eq!(std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).ok(), before);
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

#[test]
fn confirm_text_names_folders_and_keeps_full_paths_in_the_detail() {
    let (message, detail) = confirm_text("C:\\Bases\\Buh", "C:\\Bases\\УНФ");
    assert_eq!(message, "Агент сейчас работает с базой «Buh», после сохранения перейдёт на «УНФ». Сохранить?");
    assert_eq!(detail, "C:\\Bases\\Buh → C:\\Bases\\УНФ");
}

/// Круг починки 3 задачи 16: прежний текст («Сохранить?») врал про кнопку,
/// которую человек не нажимал: подключение агентов получало слово
/// «Сохранить». Текст обязан называть карточку (разработчик с десятью
/// заказчиками должен видеть, какую выбрал), последствие (агент перестанет
/// отвечать по прежней базе — сеанс перезапустится) и исход отказа
/// (останется как было), и не называть переключение ошибкой или сбоем.
#[test]
fn confirm_connect_agents_text_names_the_card_not_an_error() {
    let (message, detail) = confirm_connect_agents_text("Ромашка", "C:\\Bases\\Buh", "C:\\Bases\\Ромашка");
    assert!(message.contains("«Ромашка»"), "{message}");
    assert!(message.contains("перестанет отвечать по прежней базе"), "{message}");
    assert!(message.contains("перезапустится"), "{message}");
    assert!(message.contains("как было"), "{message}");
    assert!(!message.to_lowercase().contains("ошиб"), "переключение — не поломка: {message}");
    assert!(!message.to_lowercase().contains("сбо"), "переключение — не поломка: {message}");
    assert!(!message.contains("Сохранить"), "человек подключал агентов, а не сохранял: {message}");
    assert_eq!(detail, "C:\\Bases\\Buh → C:\\Bases\\Ромашка");
}

#[test]
fn what_a_person_typed_is_what_gets_written() {
    let saved = Connection { publication: "webserver".into(), ..Connection::default() };
    assert_eq!(base_url_to_write(&saved, "http://localhost/Buh", "webserver", "C:\\Bases\\Buh"), "http://localhost/Buh/hs/mcp-1c");
    // Пустое поле остаётся пустым: выдуманного адреса здесь не появляется.
    assert_eq!(base_url_to_write(&saved, "   ", "webserver", "C:\\Bases\\Buh"), "");
}

#[test]
fn an_own_address_survives_a_workstation_move() {
    let saved = Connection { publication: "webserver".into(), base_url: "http://localhost/UNF/hs/mcp-1c".into(), ..Connection::default() };
    assert_eq!(base_url_to_write(&saved, "http://localhost/UNF", "webserver", "C:\\Bases\\Other"), "http://localhost/UNF/hs/mcp-1c");
}

#[test]
fn a_foreign_address_waits_through_a_round_trip_to_our_own_httpd() {
    // Переключились на «публикует коннектор» и обратно — вписанное не стёрто.
    let saved = Connection {
        publication: "auto".into(),
        base_url: "http://localhost/UNF/hs/mcp-1c".into(),
        base_path: "C:\\Bases\\UNF".into(),
        ..Connection::default()
    };
    assert_eq!(base_url_to_write(&saved, "", "auto", "C:\\Bases\\UNF"), "http://localhost/UNF/hs/mcp-1c");
}

#[test]
fn in_auto_mode_the_address_still_follows_the_base_folder() {
    let saved = Connection {
        publication: "auto".into(),
        base_path: "C:\\Bases\\Buh".into(),
        base_url: cfg::derived_base_url("C:\\Bases\\Buh"),
        ..Connection::default()
    };
    assert_eq!(base_url_to_write(&saved, "", "auto", "C:\\Bases\\UNF"), cfg::derived_base_url("C:\\Bases\\UNF"));
}

#[test]
fn a_tray_key_is_written_even_when_the_rest_is_not_filled_in() {
    in_app(|cx| {
        // Свежий комплект: поля пусты, и `save_host` на них отказывает. Но
        // переключатель в меню значка — намерение человека, а не действие над
        // базой, и оно обязано пережить открытие окна: окно читает файл при
        // каждом показе, так что «в памяти» такое намерение не живёт вовсе.
        *ui_of(cx).cfg.current_mut() = Connection::default();
        let mut host = ui_of(cx).cfg.current().clone();
        host.publication = "webserver".into();
        assert!(Cfg::of_one(host.clone()).validate().is_err(), "набор нарочно негодный");
        save_tray_key(ui_of(cx), "publication", "webserver").unwrap();
        assert_eq!(ui_of(cx).cfg.current().publication, "webserver");
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("publication = \"webserver\""), "{text}");
        // Круг починки 1 задачи 4: записанный из образца файл называет блок и
        // `current` ТЕКУЩИМ соединением окна, а не подстановкой образца, — иначе
        // следующая запись не нашла бы в нём своего блока и отказала бы.
        let back: Cfg = toml::from_str(&text).expect("файл из образца разбирается");
        assert_eq!(back.current, ui_of(cx).cfg.current, "{text}");
        assert_eq!(back.current().publication, "webserver", "ключ лёг в блок этого соединения");
        assert!(back.read_notes.is_empty(), "{:?}", back.read_notes);
    });
}

/// Critical 2 ревью задачи 7: `read_to_string(..).unwrap_or_else(|_| EXAMPLE)` не отличала «файла нет» от любой другой причины отказа (антивирус держит файл, нет прав, временный сбой диска) — и в обоих случаях следующая строка писала образец ПОВЕРХ существующего файла, стирая оба шифртекста молча. Права 0o200 (писать можно, читать нельзя) — ровно такой разрыв без chmod каталога: `read_to_string` откажет не `NotFound`, а старый код после этого как ни в чём не бывало писал бы образец — право на запись у файла есть. Под root права не действуют — тест бессмыслен, пропускаем, как и соседний тест `secrets::tests::a_read_only_state_dir_is_a_named_refusal`.
#[cfg(unix)]
#[test]
fn an_unreadable_but_existing_file_refuses_instead_of_overwriting() {
    in_app(|cx| {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = "[host]\nserver = \"настоящие данные\"\n";
        std::fs::write(&path, before).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o200)).unwrap();
        let result = save_tray_key(ui_of(cx), "mode", "local");
        // Права вернуть до любых проверок — иначе отказавший `assert!` оставит файл нечитаемым, и следующая же попытка его прочитать (хоть здесь, хоть в чистке temp-каталога) наткнётся на ту же самую причину, что проверяет этот тест.
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        assert!(result.is_err(), "{result:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "файл не тронут ни на байт");
    });
}

/// Находка безопасности задачи 4 плана «Модель соединений»: переключатель в
/// трее писал ключ в `[host]`, а `toml_render::set` при отсутствии секции
/// дописывала её в конец файла — на файле с блоками `[[connection]]`
/// записанное не читал никто (чтение берёт список), а сам файл с обеими
/// половинами стал с задачи 3 отказом при чтении. То есть один щелчок в меню
/// значка делал настройки нечитаемыми, а человек видел ужесточение, которое
/// перезапуск тихо откатывал.
#[test]
fn a_tray_key_lands_in_the_current_connections_block_and_keeps_the_file_readable() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let mut two = cfg::cfg_with(&["Buh", "Ромашка"]);
        two.current = "Ромашка".into();
        std::fs::write(ui_of(cx).kit.state_path(cfg::FILE), two.render(&store).unwrap()).unwrap();
        ui_of(cx).cfg = two;
        let neighbour = ui_of(cx).cfg.connections[0].base_url.clone();
        save_tray_key(ui_of(cx), "base_url", "http://localhost/Buh/hs/mcp-1c").unwrap();
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(!text.contains("[host]"), "обеих половин в файле быть не должно — такой файл чтение отвергает:\n{text}");
        let back: Cfg = toml::from_str(&text).expect("файл после записи разбирается");
        assert!(back.read_notes.is_empty(), "и читается без находок: {:?}", back.read_notes);
        assert_eq!(back.current().base_url, "http://localhost/Buh/hs/mcp-1c", "ключ попал в блок текущего соединения");
        assert_eq!(back.connections[0].base_url, neighbour, "а соседний блок не тронут");
    });
}

/// Important 1 ревью задачи 2: переключатель в трее правит ОДИН ключ текстом,
/// а не перерисовывает файл через `render` — иначе шифртекст пароля, который
/// `ui.cfg` прочитал пустым (чужая машина или чужая учётка, `load_unchecked`),
/// заменился бы пустой строкой при первом же нажатии в меню значка, и то, что
/// ещё можно было открыть, вернувшись на свою машину, было бы потеряно.
#[test]
fn a_tray_key_write_does_not_touch_an_unreadable_password() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let mut host = ui_of(cx).cfg.current().clone();
        host.db_password = "секрет с другой машины".into();
        let rendered = Cfg::of_one(host).render(&store).unwrap();
        std::fs::write(ui_of(cx).kit.state_path(cfg::FILE), &rendered).unwrap();
        let password_line = rendered.lines().find(|l| l.starts_with("db_password = ")).unwrap().to_string();
        // «Чужая машина»: `ui_of(cx).cfg` несёт пустое поле, как после `load_unchecked`
        // на непрочитанном шифртексте — без настоящего похода за DPAPI в тесте.
        ui_of(cx).cfg.current_mut().db_password = String::new();
        save_tray_key(ui_of(cx), "mode", "local").unwrap();
        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(after.lines().any(|l| l == password_line), "шифртекст пароля должен остаться дословно:\n{after}");
    });
}

/// Блокер ревью задачи 4: `save_host` способна была записать пустой пароль
/// поверх нерасшифрованного шифртекста. Сценарий тот же, ради которого
/// писана вся задача 4: файл переехал на другую машину, `load_unchecked`
/// отдала пустое поле и список `undecryptable`, окно сказало об этом
/// словами. Человек правит что-то другое (здесь — рабочее место) и жмёт
/// «Сохранить»; форма отдаёт пустой пароль, и без защиты обычная запись
/// зашифровала бы эту пустую строку, уничтожив шифртекст, который ещё
/// можно было открыть под прежней учёткой, — тот самый исход хуже открытого
/// текста, против которого писана задача 4 (замысел, «Анти-цели»).
#[test]
fn an_unreadable_password_survives_a_save_with_an_empty_field() {
    in_app(|cx| {
        // Настоящая «чужая машина» — другой каталог, другой ключ (см.
        // `foreign_store_dir`): та подложка, что возьмёт сам `save_host`
        // (`ui_of(cx).kit.state()`), эту строку не откроет, и проверка после записи
        // внутри `write_checked` увидит то же пустое поле, что и до неё.
        let store = crate::secrets::Store::file(&foreign_store_dir("survives"));
        let mut seeded = ui_of(cx).cfg.current().clone();
        seeded.db_password = "секрет с другой машины".into();
        let rendered = Cfg::of_one(seeded).render(&store).unwrap();
        std::fs::write(ui_of(cx).kit.state_path(cfg::FILE), &rendered).unwrap();
        let password_line = rendered.lines().find(|l| l.starts_with("db_password = ")).unwrap().to_string();

        // «Чужая машина»: поле — пустое, имя — в списке, в точности как после
        // настоящего `load_unchecked` на непрочитанном шифртексте (без похода за
        // DPAPI в тесте — та же договорённость, что у соседнего теста трея выше).
        ui_of(cx).cfg.current_mut().db_password = String::new();
        ui_of(cx).cfg.undecryptable = vec![cfg::Undecryptable::new(&ui_of(cx).cfg.current().name.clone(), "db_password")];

        let host = ui_of(cx).cfg.current().clone();
        save_host(cx, host).unwrap();

        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(after.lines().any(|l| l == password_line), "шифртекст пароля должен остаться дословно:\n{after}");
        assert!(
            journal_lines(cx).iter().any(|l| l.text.contains("оставлен прежним")),
            "журнал должен сказать, что пароль оставлен прежним: {:?}",
            journal_lines(cx)
        );
    });
}

/// Другая половина того же блокера: заполненное поле заменяет шифртекст как
/// раньше. Имя поля остаётся в `undecryptable` до следующего перечитывания
/// файла (окно о вводе ещё не знает), но форма отдала непустую строку —
/// значит человек ввёл новый пароль, и стирать есть что заменить.
#[test]
fn a_freshly_typed_password_still_overwrites_an_unreadable_one() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let mut seeded = ui_of(cx).cfg.current().clone();
        seeded.db_password = "секрет с другой машины".into();
        let rendered = Cfg::of_one(seeded).render(&store).unwrap();
        std::fs::write(ui_of(cx).kit.state_path(cfg::FILE), &rendered).unwrap();
        let old_password_line = rendered.lines().find(|l| l.starts_with("db_password = ")).unwrap().to_string();

        ui_of(cx).cfg.current_mut().db_password = String::new();
        ui_of(cx).cfg.undecryptable = vec![cfg::Undecryptable::new(&ui_of(cx).cfg.current().name.clone(), "db_password")];

        let mut host = ui_of(cx).cfg.current().clone();
        host.db_password = "новый пароль рабочего места".into();
        save_host(cx, host).unwrap();

        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(!after.lines().any(|l| l == old_password_line), "новый пароль введён — старый шифртекст не обязан остаться:\n{after}");
        assert!(after.contains("db_password = \"enc1:"), "новое значение тоже зашифровано:\n{after}");
        assert!(
            !journal_lines(cx).iter().any(|l| l.text.contains("оставлен прежним")),
            "пароль заменили, а не оставили: {:?}",
            journal_lines(cx)
        );
    });
}

/// Пункт 2 ревью, круг 2: строка «пароль оставлен прежним» печаталась по
/// списку, а не по факту — если прежний литерал не нашёлся, патч молча не
/// применялся, а человек читал, что пароль цел, хотя он уже потерян. Ключа
/// `db_password` в файле нет вовсе (строку стёрли руками, или файл правили не
/// нашей программой) — `resolve_patches` обязана отказать СЛОВАМИ до любой
/// записи, и файл остаётся нетронутым ни на байт: человек видит причину и
/// ничего не теряет, вместо тихой подмены на пустоту.
#[test]
fn a_missing_previous_ciphertext_refuses_the_save_and_touches_nothing() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let mut seeded = ui_of(cx).cfg.current().clone();
        seeded.db_password = "секрет с другой машины".into();
        let rendered = Cfg::of_one(seeded).render(&store).unwrap();
        // Ключа `db_password` в файле нет вовсе — как если бы строку стёрли руками.
        let without_password: String = rendered.lines().filter(|l| !l.starts_with("db_password = ")).collect::<Vec<_>>().join("\n") + "\n";
        std::fs::write(ui_of(cx).kit.state_path(cfg::FILE), &without_password).unwrap();

        // «Чужая машина» + «ключа больше нет»: поле пустое, имя в списке — как
        // после настоящего `load_unchecked`, который на этом файле нашёл бы то же
        // самое (пустое значение по умолчанию, когда ключа нет, и т.к. оно всё
        // равно расшифровалось бы в пустую строку, не попало бы в `undecryptable`
        // само — мы доводим это условие руками, тем же приёмом, что у соседних
        // тестов, ради сценария «список говорит про поле, а в файле его нет»).
        ui_of(cx).cfg.current_mut().db_password = String::new();
        ui_of(cx).cfg.undecryptable = vec![cfg::Undecryptable::new(&ui_of(cx).cfg.current().name.clone(), "db_password")];

        let host = ui_of(cx).cfg.current().clone();
        let err = save_host(cx, host).unwrap_err();
        assert!(err.contains("пользователя базы"), "{err}");

        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert_eq!(after, without_password, "отказ — файл не тронут ни на байт");
        assert!(
            !journal_lines(cx).iter().any(|l| l.text.contains("оставлен прежним")),
            "строка не должна звучать, если ничего не подставлено: {:?}",
            journal_lines(cx)
        );
    });
}

/// Задача 10 плана «Модель соединений»: цель плана — человек может завести
/// второе соединение, — на практике не выполнялась, потому что единственный
/// писатель в продукте («Сохранить») сворачивал настройки в ОДНО соединение
/// (`Cfg::of_one`), и вторая карточка исчезала с диска при первом же
/// сохранении. Утверждение читает ФАЙЛ, а не память: потеря данных случается
/// на диске, и доказывать её надо байтами файла.
#[test]
fn saving_keeps_every_connection_on_disk_not_just_the_current_one() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        ui_of(cx).cfg = cfg::cfg_with(&["Buh", "Ромашка"]);
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        std::fs::write(&path, ui_of(cx).cfg.render(&store).unwrap()).unwrap();

        // Правим ТЕКУЩЕЕ соединение — ровно то, что делает человек в окне.
        let mut host = ui_of(cx).cfg.current().clone();
        host.db_user = "Петров".into();
        save_host(cx, host).unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 2, "на диске обязаны остаться обе карточки:\n{after}");
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 1, "name").as_deref(),
            Some("Ромашка"),
            "вторая карточка — на своём месте и под своим именем:\n{after}"
        );
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 0, "db_user").as_deref(),
            Some("Петров"),
            "правка текущей карточки доехала до диска:\n{after}"
        );
    });
}

/// Круг починки 1/5 задачи 10, находка 1: пока «Сохранить» сворачивала
/// настройки в одно соединение, негодная соседняя карточка ставила выбор
/// «отказать или молча унести её с диска». Теперь есть третий исход — писать
/// весь список, а полноту спрашивать у текущей карточки (`Cfg::validate`), —
/// и он проверяется с двух концов: отказа нет, и соседняя карточка цела на
/// ДИСКЕ, вместе со своим незаполненным полем.
#[test]
fn a_half_filled_neighbour_neither_refuses_the_save_nor_disappears() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        ui_of(cx).cfg = cfg::cfg_with(&["Buh", "Ромашка"]);
        // Так выглядит дописанный руками блок: имя есть, поля ещё не заполнены.
        ui_of(cx).cfg.connections[1].base_path = String::new();
        ui_of(cx).cfg.connections[1].project = String::new();
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        std::fs::write(&path, ui_of(cx).cfg.render(&store).unwrap()).unwrap();

        let host = ui_of(cx).cfg.current().clone();
        save_host(cx, host).expect("чужая незаполненная карточка не запирает работу с текущей");

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 2, "соседняя карточка цела на диске:\n{after}");
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 1, "base_path").as_deref(),
            Some(""),
            "и её незаполненное поле осталось незаполненным, а не выдумано:\n{after}"
        );
    });
}

/// Та же запись, но у ЧУЖОЙ карточки пароль — шифртекст, который на этой
/// машине не открывается (файл переехал, другая учётка). Загрузка отдаёт это
/// поле пустым, и запись всего списка, сделанная наивно, зашифровала бы
/// пустую строку поверх чужого шифртекста — потеря того, что ещё можно было
/// открыть, вернувшись на свою машину. Это и есть причина, по которой задача
/// 4 не могла записать весь список сама.
#[test]
fn saving_one_card_leaves_an_unreadable_password_of_another_untouched() {
    in_app(|cx| {
        let local = crate::secrets::Store::file(ui_of(cx).kit.state());
        // Настоящая «другая машина» — другой каталог, другой ключ: та подложка,
        // что возьмёт сам `save_host`, эту строку не откроет (см.
        // `foreign_store_dir`).
        let foreign = crate::secrets::Store::file(&foreign_store_dir("another-card"));
        let sealed_elsewhere = foreign.seal("db_password", "секрет с другой машины").unwrap();
        let text = cfg::cfg_with(&["Buh", "Ромашка"]).render(&local).unwrap();
        let text = common::toml_render::set_in(&text, cfg::CONNECTION, 1, "db_password", &format!("{sealed_elsewhere:?}"))
            .expect("во втором блоке есть пароль");
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        std::fs::write(&path, &text).unwrap();

        // Путь чтения настоящий: окно держит ровно то, что отдала загрузка, —
        // пустое поле у чужой карточки и её имя в списке непрочитанных.
        let kit = ui_of(cx).kit.clone();
        ui_of(cx).cfg = Cfg::load_unchecked_with(&kit, &local).unwrap();
        assert_eq!(ui_of(cx).cfg.connections[1].db_password, "", "фикстура: пароль чужой карточки не открылся");
        assert!(!ui_of(cx).cfg.undecryptable.is_empty(), "фикстура: загрузка обязана назвать непрочитанное поле");

        let host = ui_of(cx).cfg.current().clone();
        save_host(cx, host).unwrap();

        // Доказательство адресное, а не «шифртекст где-то в файле есть»: такое
        // утверждение прошло бы и в том случае, если прежний шифртекст уехал в
        // блок ДРУГОЙ карточки — ровно тот отказ, против которого писана
        // адресация по имени (`cfg::block_in`, `cfg::previous_literal`). Поэтому
        // спрашиваем, что он лежит в блоке ЧУЖОЙ карточки, и отдельно — что у
        // текущей пароль свой, а не чужой (находка 2 круга починки 1/5).
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 1, "db_password").as_deref(),
            Some(sealed_elsewhere.as_str()),
            "байты чужого шифртекста обязаны остаться в блоке своей карточки дословно:\n{after}"
        );
        let mine = common::toml_render::get_in(&after, cfg::CONNECTION, 0, "db_password").expect("у текущей карточки пароль напечатан");
        assert_ne!(mine, sealed_elsewhere, "чужой шифртекст не обязан появиться в блоке текущей карточки:\n{after}");
    });
}

/// Задача 4 плана «Интерфейс»: имя карточки — слова человека, и пустые или
/// пробельные слова адресацию по имени (`set_current`/`previous_literal`)
/// найдут не туда. Отказ — до какой-либо записи.
#[test]
fn an_empty_name_is_refused_with_words() {
    in_app(|cx| {
        assert!(rename(ui_of(cx), "Buh", "   ").unwrap_err().contains("имя"));
    });
}

/// Главная мина задачи (Review Focus плана): если имя уже занято другой
/// карточкой, переименование обязано отказать, а не переписать первую,
/// найденную адресацией по имени. Отказ не трогает файл ни на байт.
#[test]
fn a_name_already_taken_is_refused_and_touches_nothing() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();
        let e = rename(ui_of(cx), "Buh", "Ромашка").unwrap_err();
        assert!(e.contains("Ромашка"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });
}

/// Первую карточку можно НАЗВАТЬ (решение ведущего, третья волна починки по
/// ревью всей ветки). Только что заведённая карточка пуста — ровно такой её
/// отдаёт ответ онбординга, — и `rename` спрашивает у списка правила списка
/// (`Cfg::validate_list`), а не полноту полей.
///
/// Чем это было: `panel::Panel::write` зовёт `rename` ПЕРВЫМ и на его отказе
/// останавливает всё («записывать поля под именем, которого человек не
/// получил, не за что»), а `rename` проверял `ui.cfg`, куда поля из формы
/// ещё не попали — их кладёт `save_host`, до которого дело не доходит.
/// Человек на первом экране заводил карточку, вписывал имя И путь к базе,
/// жал «Сохранить» — и читал отказ «base_path — путь к базе» про поле,
/// которое только что заполнил. Назвать первую карточку было нельзя вовсе.
#[test]
fn a_freshly_created_card_can_be_given_a_name_before_its_fields_are_filled() {
    in_app(|cx| {
        ui_of(cx).cfg.connections.clear();
        ui_of(cx).cfg.current = String::new();
        let made = add_connection(ui_of(cx), "accept").unwrap();

        rename(ui_of(cx), &made, "Бухгалтерия").unwrap();

        assert!(ui_of(cx).cfg.by_name("Бухгалтерия").is_some(), "новое имя в памяти");
        assert!(ui_of(cx).cfg.by_name(&made).is_none(), "прежнего имени в памяти больше нет");
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("name = \"Бухгалтерия\""), "и в файле:\n{text}");
        assert!(!text.contains(&format!("{made:?}")), "прежнего имени в файле не осталось:\n{text}");
    });
}

/// Ослаблена ТОЛЬКО полнота полей карточки: правила СПИСКА переименование
/// держат целиком. Файл с двумя карточками к одной базе (или с вложенными
/// папками) человек может завести руками, и смена имени в таком файле
/// отказывает, как раньше, — иначе `rename` молча пронесла бы мимо парных
/// запретов то, что `save_host` отвергает.
#[test]
fn renaming_still_obeys_the_rules_of_the_list() {
    // Две карточки к ОДНОЙ базе — запрет учебной лицензии.
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection { name: "Ромашка".into(), project: "C:\\proj\\Ромашка".into(), ..current });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();
        let e = rename(ui_of(cx), "Ромашка", "Василёк").unwrap_err();
        assert!(e.contains("одна база, одно соединение"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });

    // Папка одной вложена в папку другой — запрет про потерю файлов. СВОЁ
    // приложение, а не то же: в прежнем списке «Ромашка» уже есть, и
    // переименование отказало бы раньше, за одну базу на двоих.
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Buh\\inner".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let e = rename(ui_of(cx), "Ромашка", "Василёк").unwrap_err();
        assert!(e.contains("папка принадлежит одному соединению"), "{e}");
    });
}

/// Переименование текущей карточки обязано переписать оба места, где живёт
/// её имя: собственный блок и корневой `current` — иначе файл остался бы со
/// ссылкой на имя, которого в списке больше нет.
#[test]
fn renaming_the_current_connection_rewrites_both_the_block_and_the_root_current() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        rename(ui_of(cx), "Buh", "Ромашка").unwrap();
        assert_eq!(ui_of(cx).cfg.current, "Ромашка");
        assert_eq!(ui_of(cx).cfg.current().name, "Ромашка");
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("current = \"Ромашка\""), "{text}");
        assert!(text.contains("name = \"Ромашка\""), "{text}");
        assert!(!text.contains("\"Buh\""), "{text}");
    });
}

/// Переименование карточки на её же нынешнее имя — не правка, а её
/// отсутствие (Minor круга починки 1 задачи 4, отложенная до этой задачи
/// нарочно): до этой правки `rename` всё равно читала файл и писала его
/// назад без единого отличия. Из окна этот случай недостижим (`Panel::write`
/// зовёт `rename` только при изменённом имени) — но `rename` — `pub`
/// функция, и прямой вызов с тем же именем остаётся законным входом, не
/// ошибкой программиста; трогать диск под него незачем независимо от того,
/// бережёт ли это сегодня какого-то конкретного вызывающего.
///
/// Строка `name` в фикстуре нарочно переписана БЕЗ пробелов вокруг `=`
/// (`toml_render::set_in` ищет ключ без оглядки на пробелы — `t.trim()`), а
/// канонический вид, который напишет перерисовка, — С пробелами. Запись
/// значения, даже равного прежнему, нормализовала бы строку обратно —
/// простое сравнение «после» с «до» заметило бы эту подмену там и только
/// там, если запись и правда случилась (без неё байты не меняются вовсе, а
/// с ней — меняется пробел, которого иначе взяться было бы неоткуда).
#[test]
fn renaming_a_card_to_its_own_name_touches_no_file() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let canonical = std::fs::read_to_string(&path).unwrap();
        let before = canonical.replacen("name = \"Buh\"", "name=\"Buh\"", 1);
        assert_ne!(before, canonical, "фикстура: строка имени и правда нашлась и была переписана");
        std::fs::write(&path, &before).unwrap();

        rename(ui_of(cx), "Buh", "Buh").unwrap();

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            before,
            "имя не изменилось — файл не тронут ни байтом (перепись нормализовала бы пробелы вокруг «=»)"
        );
        assert_eq!(ui_of(cx).cfg.current().name, "Buh");
    });
}

/// Круг починки 1 задачи 7, Minor 3: «нет такой карточки» отвечает на
/// другой вопрос, чем «переименование на своё же имя», и обязан прозвучать
/// первым. До этой правки ранний `Ok(())` (тест выше) стоял раньше проверки
/// существования, и `rename(ui, "Нет", "Нет")` молча удавался бы — совпали
/// имена, а не то, что карточка нашлась.
#[test]
fn renaming_a_card_that_does_not_exist_is_refused_even_when_the_names_match() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = rename(ui_of(cx), "Нет", "Нет").unwrap_err();

        assert!(e.contains("в списке нет карточки «Нет»"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });
}

/// Та же запись, но карточка НЕ текущая (список важен для адресации —
/// задача 2): корневой `current` трогать не должно, а переименованная
/// карточка переживает запись со своими полями.
#[test]
fn renaming_a_connection_that_is_not_current_leaves_the_root_current_alone() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        rename(ui_of(cx), "Ромашка", "Василёк").unwrap();
        assert_eq!(ui_of(cx).cfg.current, "Buh", "текущим осталось прежнее соединение");
        let renamed = ui_of(cx).cfg.connections.iter().find(|c| c.name == "Василёк").expect("карточка переименована в памяти");
        assert_eq!(renamed.base_path, "C:\\Bases\\Ромашка", "поля карточки не тронуты, тронуто только имя");
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("current = \"Buh\""), "{text}");
        assert!(text.contains("name = \"Василёк\""), "{text}");
        assert!(!text.contains("\"Ромашка\""), "{text}");
    });
}

// Круг починки 1, находка Important 1 ревью: прежний файл с одной секцией
// `[host]` — форма эталонного комплекта (`C:\dev1c-connect-kit`). До правки
// `rename` писала новое имя в `name` этой секции, а следующее чтение
// немедленно затирало его выводом из каталога базы — переименование не
// приживалось. Тест `renaming_sticks_on_the_old_single_host_file_shape`,
// доказывавший починку, удалён задачей 15 плана «Интерфейс» вместе с самой
// секцией: файл такой формы теперь отказ словами ещё при разборе, и `rename`
// на нём просто не вызвать — `ui.cfg` неоткуда взять.

/// **Новой карточке права НЕ наследуются** (задача 4б-3): профиль перестал быть полем карточки, и права — это выдача, которую
/// человек делает сам, по одному разу на базу.
///
/// Прежде новая карточка брала профиль предыдущей (задача 5 плана «Интерфейс»), и это было верно для ПОЛЯ. Для выданного права так
/// нельзя: наследовать доступ к новой базе от соседней значило бы выдать его за человека. Названный случай замысла — «Агентам
/// доступ не предоставлен».
#[test]
fn a_new_card_inherits_no_rights() {
    in_app(|cx| {
        set_profile(cx, "Buh", "developer").expect("у прежней карточки права есть");
        let name = add_connection(ui_of(cx), "accept").unwrap();
        let state = ui_of(cx).kit.state().to_path_buf();
        let fresh = ui_of(cx).cfg.by_name(&name).expect("карточка добавлена").id();
        assert!(
            crate::access::granted_here(&state, &fresh).unwrap().is_empty(),
            "новой базе прав не выдано — выдачу человек делает сам, щелчком по профилю"
        );
    });
}

/// Добавление — не переключение: агент, который прямо сейчас отвечает из
/// своей базы, не обязан молча перескочить на пустую новую карточку.
#[test]
fn adding_a_card_does_not_switch_the_current_base() {
    in_app(|cx| {
        let was = ui_of(cx).cfg.current().name.clone();
        add_connection(ui_of(cx), "accept").unwrap();
        assert_eq!(ui_of(cx).cfg.current().name, was, "переключение текущей — отдельное действие человека");
    });
}

/// Первый экран продукта: список соединений ПУСТ (свежий комплект — файла
/// настроек нет вовсе, `disk_count == 0`), человек жмёт ответ онбординга.
/// Решение ведущего второй волны починки: это обязано заводить карточку, а
/// не отказывать. До правки `add_connection` спрашивал полноту полей новой
/// карточки (`Cfg::validate`), а на пустом списке она же становится ТЕКУЩЕЙ
/// (`Cfg::current()` отдаёт первую при пустом корневом `current`) — и первое
/// нажатие в жизни программы отвечало «base_path — путь к базе или
/// сервер\база» про поле, которого человек ещё не видел. Карточка заводится
/// пустой НАРОЧНО: поля вписывают в ней и жмут «Сохранить», где и стоит
/// полная проверка.
///
/// Оба ответа онбординга (`link::onboarding_answers`) — и зовущий, и
/// принимающий: роль на годность списка не влияет, но проверять надо то, что
/// человек реально нажмёт.
#[test]
fn an_onboarding_answer_on_an_empty_list_creates_the_first_card() {
    for role in ["accept", "dial"] {
        let mut ui = Ui::for_test();
        ui.cfg.connections.clear();
        ui.cfg.current = String::new();
        assert!(!ui.kit.state_path(cfg::FILE).exists(), "свежий комплект: файла настроек нет вовсе");

        let name = add_connection(&mut ui, role).unwrap();

        assert_eq!(ui.cfg.by_name(&name).expect("карточка в памяти").role, role);
        let written = std::fs::read_to_string(ui.kit.state_path(cfg::FILE)).expect("и на диске");
        assert_eq!(common::toml_render::count(&written, cfg::CONNECTION), 1, "{written}");
        assert!(written.contains(&format!("name = {name:?}")), "{written}");
        // Онбординг кончается СОСТОЯНИЕМ: список больше не пуст.
        assert!(!crate::gui::link::onboarding_shown(&ui.cfg), "онбординг кончился — карточка есть");
    }
}

/// **Заведение карточки тоже не стирает неисполненный запрет — ту же строку, которой заперт замок** (ревью 6.3).
///
/// Чем опасен случай: отказ я поставил сперва у одной дороги печати («Сохранить»), а эта печатает мимо неё и стирала строку молча —
/// починен был один из пары, наш старейший разряд. Теперь обе зовут один отказ (`cfg::refuse_to_print_over_the_file`), и проба
/// стоит у ВТОРОЙ: у первой свои круги в `cfg`.
///
/// Круг целиком: запрет дописан рукой в файл → «Новое соединение» → отказ словами, называющий место → **файл не тронут ни на байт**
/// и новой карточки в памяти не появилось. Последние два шага и есть вся проба: отказ, после которого карточка всё-таки заведена,
/// не стоит ничего.
#[test]
fn creating_a_card_does_not_erase_a_prohibition_either() {
    in_app(|cx| {
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        // Файл на диске заводит само «Сохранить»: стенд обязан идти продуктовой дорогой, а не писать настройки руками.
        let host = ui_of(cx).cfg.current().clone();
        save_host(cx, host).unwrap();
        let was = std::fs::read_to_string(&path).unwrap();
        let before = ui_of(cx).cfg.connections.len();

        // Человек дописал запрет руками, пока окно открыто.
        let on_disk = format!("write = \"read_only\"\n{was}");
        std::fs::write(&path, &on_disk).unwrap();

        let err = add_connection(ui_of(cx), "accept").expect_err("печать стёрла бы запрет — карточке тут не завестись");
        assert!(err.contains("в корне"), "отказ называет место, которое править: {err}");
        assert!(std::fs::read_to_string(&path).unwrap() == on_disk, "файл не тронут ни на байт");
        assert_eq!(ui_of(cx).cfg.connections.len(), before, "и в памяти карточки не прибавилось");
    });
}

/// Ослабление касается ТОЛЬКО полноты полей новой карточки: правила СПИСКА
/// (`Cfg::validate_list`) заведение по-прежнему спрашивает целиком, и обоим
/// парным запретам отказывает, как раньше. Проверяется руками поставленным
/// столкновением: у новой карточки поля пустые, поэтому сталкивать её не с
/// чем — сталкиваем вторую карточку, заполненную так же, как первая (ровно
/// то, что человек получит, вписав в новую карточку занятую базу и папку, а
/// потом нажав «Добавить» ещё раз).
#[test]
fn creating_a_card_still_obeys_the_rules_of_the_list() {
    // Та же база у двух карточек — запрет учебной лицензии (одна база, одно
    // соединение).
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        let twin = Connection { name: "Ромашка".into(), project: "C:\\proj\\Ромашка".into(), ..current };
        ui_of(cx).cfg.connections.push(twin);
        let err = add_connection(ui_of(cx), "accept").unwrap_err();
        assert!(err.contains("одна база, одно соединение"), "{err}");
    });

    // Та же папка — запрет про потерю файлов в чужой папке. СВОЁ приложение, а
    // не то же: список соседей здесь другой, и вторая «Ромашка» в одном списке
    // отказала бы раньше, уже за повтор имени.
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        let twin = Connection { name: "Ромашка".into(), base_path: "C:\\Bases\\Ромашка".into(), ..current };
        ui_of(cx).cfg.connections.push(twin);
        let err = add_connection(ui_of(cx), "accept").unwrap_err();
        assert!(err.contains("папка принадлежит одному соединению"), "{err}");
    });
}

/// Роль приходит параметром — кнопка списка ставит `"accept"`, онбординг
/// (задача 11) передаст свою.
#[test]
fn the_role_parameter_lands_on_the_new_card() {
    in_app(|cx| {
        let name = add_connection(ui_of(cx), "dial").unwrap();
        assert_eq!(ui_of(cx).cfg.by_name(&name).unwrap().role, "dial");
    });
}

/// Ответ человека на вопрос «Это соединение» (`link::onboarding_answers`) —
/// и зовущий, и принимающий — говорит, что конец не один: он задаёт ОБЕ оси
/// заводимой карточки сразу, не только роль. До правки `add_connection`
/// оставлял `mode` умолчанием `Connection::default()` — «local» — и первый же
/// экран после ответа противоречил ответу (замер на живом окне 9.11).
#[test]
fn an_answer_about_connecting_creates_a_card_that_is_not_local() {
    for role in ["accept", "dial"] {
        let mut ui = Ui::for_test();
        ui.cfg.connections.clear();
        ui.cfg.current = String::new();
        let name = add_connection(&mut ui, role).unwrap();
        let card = ui.cfg.by_name(&name).expect("карточка добавлена");
        assert_eq!(card.role, role);
        assert_eq!(card.mode, "tunnel", "ответ про код — ответ не про одну машину: {role}");
    }
}

/// **Третий ответ того же вопроса заводит карточку сам** — находка владельца
/// 8.12 на живом окне: «а у нас не должно быть ещё локальное подключение, всё
/// на этой машине?». Меню «+ Новое соединение» предлагало два ответа из трёх,
/// и карточку одной машины из окна нельзя было завести вовсе.
///
/// Проверяется не только `mode`: роль у такой карточки не решает ничего
/// (второй стороны нет), но словом она обязана быть РАЗОБРАННЫМ — иначе
/// карточка встала бы в списке под подписью «Непонятно, как подключаются», а
/// выдача кода отказала бы ей словами про нераспознанное слово
/// (`Connection::role`, `codes::no_code_note`). И база у неё здесь: уход в
/// «одну машину» из карточки ставит `base_here = true` тем же правилом
/// (`panel::axis_plan`).
///
/// Ответ берётся из словаря (`link::topology_answers`), а не литералом: это
/// ровно то, что человек нажмёт в меню.
#[test]
fn the_single_machine_answer_creates_a_local_card() {
    in_app(|cx| {
        let answer = crate::gui::link::topology_answers()[0].1;
        assert_eq!(answer, "local", "первый ответ словаря — «Всё на одной машине»");
        ui_of(cx).cfg.connections.clear();
        ui_of(cx).cfg.current = String::new();
        let name = add_connection(ui_of(cx), answer).unwrap();
        let card = ui_of(cx).cfg.by_name(&name).expect("карточка добавлена");
        assert_eq!(card.mode, "local", "человек ответил «всё на одной машине», а карточка вышла туннельной");
        assert!(card.role().is_ok(), "роль локальной карточки не решает ничего, но разобраться обязана: {:?}", card.role());
        assert!(card.base_is_here(), "у карточки одной машины база здесь");
        let written = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).expect("и на диске");
        assert!(written.contains("mode = \"local\""), "{written}");
    });
}

/// Пустой путь базы у новой карточки — имя «Соединение N», тем же правилом,
/// что у первого соединения свежего комплекта (`cfg::default_name`).
#[test]
fn an_empty_base_path_names_the_card_by_number() {
    in_app(|cx| {
        let name = add_connection(ui_of(cx), "accept").unwrap();
        assert_eq!(name, "Соединение 1");
    });
}

/// Главная мина (Review Focus плана, тот же приём, что у `rename`): блок с
/// именем «Соединение 1» дописан в файл руками, пока окно открыто — `ui.cfg`
/// об этом не знает. Занятость имени смотрим и на ДИСКЕ, не только в
/// памяти, иначе вторая карточка получила бы то же имя, что и дописанная
/// руками, и следующее чтение отвергло бы файл целиком (`Cfg::validate`,
/// уникальность имён).
#[test]
fn a_name_taken_only_on_disk_is_skipped_too() {
    in_app(|cx| {
        with_params_file(ui_of(cx)); // на диске — только "Buh"
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let hand = Connection { name: "Соединение 1".into(), ..Connection::default() };
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(&cfg::connection_block(&hand, &store).unwrap());
        std::fs::write(&path, &text).unwrap();

        let name = add_connection(ui_of(cx), "accept").unwrap();
        // `cfg::default_name` отделяет хвостовой номер занятого «Соединение 1» от
        // базового имени и наращивает ЕГО — «Соединение 2», а не «Соединение 1 2»
        // (то же правило, что у двух одноимённых баз, применённое к собственному
        // номеру базового имени).
        assert_eq!(name, "Соединение 2", "«Соединение 1» занято на диске, в памяти его не было вовсе");
    });
}

/// Запись — точечная: дописывается РОВНО один новый блок, байты соседних
/// блоков (включая уже дописанный руками) не трогаются (тот же приём, что у
/// `rename`, не полная перерисовка через `write_checked`).
#[test]
fn adding_a_card_appends_one_block_and_leaves_the_rest_byte_for_byte() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let name = add_connection(ui_of(cx), "accept").unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.starts_with(&before), "прежний текст файла обязан остаться дословно впереди:\n{after}");
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 2, "{after}");
        assert_eq!(common::toml_render::get_in(&after, cfg::CONNECTION, 1, "name").as_deref(), Some(name.as_str()), "{after}");
        assert_eq!(ui_of(cx).cfg.connections.len(), 2, "новая карточка попала и в память");
    });
}

/// Свежий комплект — файла параметров ещё нет вовсе. Добавление второй
/// карточки до первого «Сохранить» не должно отказывать: печатать список
/// целиком из памяти здесь нечем рисковать — на диске и так пока ничего нет.
#[test]
fn adding_a_card_before_the_first_save_writes_a_fresh_file() {
    in_app(|cx| {
        assert!(!ui_of(cx).kit.state_path(cfg::FILE).exists());
        let name = add_connection(ui_of(cx), "accept").unwrap();
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert_eq!(common::toml_render::count(&text, cfg::CONNECTION), 2, "{text}");
        let back: Cfg = toml::from_str(&text).expect("файл разбирается");
        assert!(back.connections.iter().any(|c| c.name == name));
        assert_eq!(back.current, ui_of(cx).cfg.current, "текущее соединение не сменилось");
    });
}

/// Круг починки 1, Critical ревью: `add_connection` на файле без блоков
/// `[[connection]]` печатает список целиком из памяти. Если пароль
/// какого-то соединения не расшифровался на этой машине, он лежит в памяти
/// ПУСТОЙ строкой (`ui.cfg.undecryptable` называет поле) — наивная печать
/// записала бы это пустое поле на диск поверх настоящего шифртекста,
/// безвозвратно и молча. Отказ обязан сработать ДО какой-либо записи, и
/// файл обязан остаться байт в байт прежним.
///
/// Задача 15 плана «Интерфейс» убрала прежнюю секцию `[host]` — до неё
/// нулевой счёт блоков на НЕпустом файле означал либо свежий комплект, либо
/// именно её, и фикстура этого теста держала файл старой формы с чужим
/// шифртекстом внутри. Секция ушла, но сам путь («блоков нет — печатаем из
/// памяти») остался нужен свежему файлу, и защита от тихой потери чужого
/// пароля обязана остаться на месте (ровно она чуть не подвела задачу 5) —
/// фикстура здесь держит руками написанный файл без единого блока, которым
/// теперь и достигается `disk_count == 0`, без упоминания формы, которой
/// больше нет.
///
/// «Обратный ход» (проверен руками при подготовке задачи, см. отчёт): без
/// защиты (`if !ui.cfg.undecryptable.is_empty() { return Err(..) }` в
/// `add_connection`) этот тест падает на первой строке — `unwrap_err()`
/// паникует на `Ok("Соединение 1")`, потому что добавление молча
/// проходит — а прежний шифртекст на диске в этот момент уже заменён
/// пустым полем (`store.seal("db_password", "")` отдаёт пустую строку как
/// есть, и она ушла на диск поверх настоящего шифртекста): ровно та потеря
/// пароля, против которой писан круг починки.
#[test]
fn add_connection_refuses_instead_of_wiping_an_unreadable_password_when_disk_has_no_blocks_yet() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let name = ui_of(cx).cfg.current().name.clone();
        let ciphertext = store.seal("db_password", "секрет с другой машины").unwrap();
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = format!("# правка руками, блока [[connection]] тут пока нет\ndb_password = {ciphertext:?}\n");
        std::fs::write(&path, &before).unwrap();
        assert_eq!(common::toml_render::count(&before, cfg::CONNECTION), 0, "фикстура: файл без единого блока");

        // «Чужая машина»: пароль не открылся, поле пустое, имя — в списке
        // непрочитанного, тем же приёмом, что у соседних тестов `save_host`.
        ui_of(cx).cfg.current_mut().db_password = String::new();
        ui_of(cx).cfg.undecryptable = vec![cfg::Undecryptable::new(&name, "db_password")];

        let err = add_connection(ui_of(cx), "accept").unwrap_err();
        assert!(err.contains(&name) && err.contains("пароль"), "{err}");

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after, before, "отказ — файл не тронут ни на байт, прежний шифртекст цел");
    });
}

/// Круг починки 1 задачи 7, Important 1: та же защита, что у соседнего
/// теста выше, но с ДВУМЯ непрочитанными карточками сразу — отказ обязан
/// читаться во множественном числе целиком (существительное, глагол,
/// местоимение и хвост «введите пароли заново» — Minor 1 того же круга).
/// Причина взята из `cfg::undecryptable_reason(true)` ДИНАМИЧЕСКИ, а не
/// переписана в тесте своим литералом: если `add_connection` однажды
/// перестанет звать общую функцию и вернёт собственную копию слов, этот
/// тест поймает расхождение сам, без переписывания руками — ровно то, чего
/// не хватало до этого круга (`cfg::UNDECRYPTABLE_REASON` раньше была
/// фразой целиком в единственном числе, и множественная ветка несла свой,
/// отдельный литерал, за которым никто не следил).
#[test]
fn add_connection_refuses_with_a_number_agreeing_reason_for_several_unreadable_cards() {
    in_app(|cx| {
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = "# правка руками, блока [[connection]] тут пока нет\n";
        std::fs::write(&path, before).unwrap();
        assert_eq!(common::toml_render::count(before, cfg::CONNECTION), 0, "фикстура: файл без единого блока");

        ui_of(cx).cfg.current_mut().db_password = String::new();
        ui_of(cx).cfg.undecryptable =
            vec![cfg::Undecryptable::new("Buh", "db_password"), cfg::Undecryptable::new("Ромашка", "db_password")];

        let err = add_connection(ui_of(cx), "accept").unwrap_err();
        assert!(err.contains(&cfg::undecryptable_reason(true)), "{err}");
        assert!(err.contains("карточек") && err.contains("их в окне"), "{err}");
        assert!(err.contains("введите пароли заново"), "хвост рассогласован числом: {err}");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ — файл не тронут ни на байт");
    });
}

/// Круг починки 1, находка Important 2 ревью: занятость имени смотрим не
/// только по памяти (`Cfg::by_name`), но и по файлу — блок `to` мог
/// появиться там рукой, пока окно открыто, и `ui.cfg` об этом не знает.
/// Молча разрешённая запись дописала бы в файл ВТОРОЙ блок с тем же именем
/// — следующее чтение отвергло бы файл целиком (`Cfg::validate`), то есть
/// окно вовсе не открылось бы.
#[test]
fn a_name_already_on_disk_but_not_in_memory_is_refused_and_touches_nothing() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        // Рука человека: блок «Ромашка» дописан прямо в файл, пока окно открыто
        // — ui_of(cx).cfg о нём ничего не знает.
        let current = ui_of(cx).cfg.current().clone();
        let mut hand = ui_of(cx).cfg.clone();
        hand.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        std::fs::write(&path, hand.render(&store).unwrap()).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        let e = rename(ui_of(cx), "Buh", "Ромашка").unwrap_err();
        assert!(e.contains("Ромашка"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет, второй блок «Ромашка» не появляется");
    });
}

/// Задача 6 плана «Интерфейс»: переключение текущей — действие человека из
/// окна, и о нём обязана сказать строка журнала (как и о других действиях
/// над списком, задачи 4 и 5) — иначе человек не поймёт, почему агент вдруг
/// отвечает из другой базы.
#[test]
fn switching_the_current_connection_says_so_in_the_log() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));

        connect_agents(cx, "Ромашка").unwrap();

        assert_eq!(ui_of(cx).cfg.current, "Ромашка");
        assert!(
            journal_lines(cx).iter().any(|l| l.text.contains("Ромашка")),
            "без строки человек не поймёт, почему агент ответил странно: {:?}",
            journal_lines(cx)
        );
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("current = \"Ромашка\""), "{text}");
    });
}

/// Critical ревью круга починки 2 задачи 16: `save::connect_agents` остаётся
/// тем, что говорит её докстрока — ОДИН ключ в toml и `ui.cfg`, и не
/// больше. Перецикл живого сеанса (гашение, пересчёт готовности и замка,
/// значок, подъём заново) — работа ВЫЗЫВАЮЩЕГО (`gui::tray::request_connect_agents`
/// / `apply_connect_agents`), а не этой функции: до круга починки 2 его не
/// было вовсе, и сеанс оставался поднятым с параметрами ПРЕЖНЕГО текущего
/// соединения — другая база, другой логин, другой транспорт, агент молча
/// отвечал не из той базы, которую показывает окно. Тест фиксирует саму
/// границу прямо здесь, а не только в комментарии: ни сеанс, ни замок
/// `save::connect_agents` сама не трогает.
#[test]
fn connect_agents_alone_does_not_touch_the_session_or_the_gate() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let gen_before = conn(cx).session_gen;
        let gate_before = conn(cx).gate.clone();

        connect_agents(cx, "Ромашка").unwrap();

        assert_eq!(conn(cx).session_gen, gen_before, "`save::connect_agents` не гасит и не перезапускает сеанс сам");
        assert!(conn(cx).session.is_some(), "прежний сеанс остался висеть — перецикл делает вызывающий");
        assert_eq!(conn(cx).gate, gate_before, "`save::connect_agents` не пересчитывает замок сам");
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

/// Review Focus плана, задача 6: переключение текущей на соединение, у
/// которого база на той стороне (`base_here = false`), — путь к базе пустой
/// там законно (снятый замок `Connection::validate`), и это не повод
/// запирать окно.
#[test]
fn switching_to_a_connection_whose_base_is_elsewhere_is_not_locked() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_here: false,
            base_path: String::new(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));

        connect_agents(cx, "Ромашка").unwrap();
        assert_eq!(ui_of(cx).cfg.current, "Ромашка");
    });
}

/// Неизвестное имя — отказ словами (тот же текст, что у `Cfg::switch_current`,
/// который уже проверяет и пустой список, и опечатку в имени), файл не
/// тронут.
#[test]
fn switching_to_an_unknown_name_is_refused_and_touches_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = connect_agents(cx, "Ромашка").unwrap_err();
        assert!(e.contains("Ромашка"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });
}

/// Отложенная мелочь задачи 6 прошлой ветки (`2026-11-03-interface`):
/// карточка существует по имени, но её собственные поля не проходят
/// `Connection::validate` (роль из тех, что опечатка руками в файле могла
/// внести, пока окно открыто) — переключение на такую карточку обязано
/// отказать словами, а не сделать поломанную карточку текущей. Симметрично
/// `a_broken_neighbour_does_not_refuse_the_current_card_but_refuses_when_it_becomes_current`
/// в `cfg.rs`: там это доказано на уровне модели, здесь — на пути окна.
#[test]
fn switching_to_an_invalid_card_is_refused_with_words() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            role: "сервер".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = connect_agents(cx, "Ромашка").unwrap_err();
        // Слова — для ОКНА: оно называет величину так, как она подписана на экране, и выбор предлагает щелчком. Имя ключа `role` и его
        // годные значения остаются читателю файла — их снимает `cfg::said_in_window` (её докстрока, задача 6 плана).
        assert!(e.contains("как подключается это соединение"), "отказ называет величину словами человека: {e}");
        assert!(!e.contains("role") && !e.contains("accept") && !e.contains("dial"), "и ни ключа toml, ни его значений: {e}");
        assert_eq!(ui_of(cx).cfg.current, "Buh", "отказ не переключает текущее");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });
}

/// Задача 7 плана «Интерфейс»: смена профиля меняет подпись папки и набор
/// инструментов ЭТОЙ карточки — не папку и не соседа. У соседа своя папка (не
/// конфликтует с «Buh»), и её профиль нетронутым остаётся лучшим
/// доказательством, что запись ушла в чужой блок, не в этот.
#[test]
fn changing_one_cards_profile_leaves_the_others_and_the_folders_alone() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let folder = ui_of(cx).cfg.by_name("Buh").unwrap().project.clone();
        set_profile(cx, "Ромашка", "business").expect("у соседней карточки свои права");

        set_profile(cx, "Buh", "developer").unwrap();

        let state = ui_of(cx).kit.state().to_path_buf();
        let (buh, romashka) = (ui_of(cx).cfg.by_name("Buh").unwrap().id(), ui_of(cx).cfg.by_name("Ромашка").unwrap().id());
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().project, folder, "меняется подпись папки, не папка");
        assert_eq!(crate::access::granted_here(&state, &buh).unwrap(), crate::access::Profile::Developer.abilities().unwrap());
        assert_eq!(
            crate::access::granted_here(&state, &romashka).unwrap(),
            crate::access::Profile::BusinessUser.abilities().unwrap(),
            "соседняя карточка не тронута: рёбра ключуются парой «база — держатель», и выдача одной базе другую не задевает"
        );
        // И файл параметров этой правкой не трогается вовсе: права живут в своём файле. Ищется именно КЛЮЧ, а не слово: про
        // уехавший `profile` в образце есть строка-объяснение, и запрет на слово краснел бы на ней, а не на настоящей беде.
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(!text.lines().any(|l| l.trim_start().starts_with("profile")), "ключа профиля в настройках больше нет: {text}");
    });
}

/// Review Focus плана, задача 7: папка этой карточки уже «занята» соседом по
/// правилу конфликта папок (`folder_conflict`) — ровно то, на чём отказала
/// бы полная `save_host` через `Cfg::validate()`. Профиль папку не трогает,
/// поэтому отказа тут быть не должно: `set_profile` не ходит в `validate()`,
/// он пишет один ключ тем же приёмом, что `save_tray_key`.
#[test]
fn a_folder_conflict_with_a_neighbour_does_not_block_changing_the_profile() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: current.project.clone(), // та же папка, что у «Buh» — конфликт
            ..current.clone()
        });
        with_params_file(ui_of(cx));
        assert!(ui_of(cx).cfg.validate().is_err(), "в фикстуре действительно конфликт папок");

        set_profile(cx, "Buh", "developer").unwrap();

        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        assert_eq!(crate::access::granted_here(&state, &card).unwrap(), crate::access::Profile::Developer.abilities().unwrap());
    });
}

/// Неизвестное имя профиля — отказ словами РАНЬШЕ любой записи, и прав он не выдаёт ни одного.
///
/// Разбирает имя тот же один сказатель, который его и печатает (`access::Profile::of_word`), а молчаливый откат на бизнес-набор
/// скрыл бы опечатку ровно там, где человек раздаёт права.
#[test]
fn an_unknown_profile_refuses_and_grants_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name("Buh").unwrap().id();

        let e = set_profile(cx, "Buh", "бухгалтер").unwrap_err();

        // Словами человека, и БЕЗ хвоста для файла: читатель здесь — журнал окна (`cfg::said_in_window`).
        assert!(e.contains("профиль «бухгалтер» не распознан"), "{e}");
        assert!(crate::access::granted_here(&state, &card).unwrap().is_empty(), "отказ не выдаёт ни одного права");
        assert!(ui_of(cx).allowed.is_empty(), "и снимка в окне не трогает");
    });
}

/// Critical круга починки 1 задачи 14. Форма карточки (`panel::host_of`)
/// ВСЕГДА говорит «база здесь» и отдаёт пустыми поля, которых карточка не
/// показывает (`panel::shown_fields`), а `save_host` заменяет соединение
/// целиком. Без переноса топологии и непоказанных полей карточка «база на
/// той стороне» получала одно из двух: отказ `validate()` про поле, которого
/// на экране НЕТ, или молчаливый переворот топологии в «база здесь» вместе с
/// путём, оставшимся в поле от ранее открытой карточки. Второе и есть
/// молчаливо неверное: ветвление по топологии в записи не держалось.
#[test]
fn a_card_whose_base_is_elsewhere_keeps_its_topology_and_gets_no_base_path() {
    in_app(|cx| {
        {
            let c = ui_of(cx).cfg.current_mut();
            c.base_here = false;
            c.base_path = String::new();
            c.db_user = String::new();
            c.db_password = String::new();
        }
        with_params_file(ui_of(cx));
        // Форма такой карточки: показана одна папка, всё прочее `host_of`
        // отдаёт пустым — а в поле «База» лежит путь от ранее открытой карточки.
        let form = Connection {
            base_here: true,
            base_path: "C:\\Bases\\Чужая".into(),
            project: ui_of(cx).cfg.current().project.clone(),
            ..Connection::default()
        };
        save_host(cx, form).unwrap();

        let c = ui_of(cx).cfg.current();
        assert!(!c.base_here, "топология карточки записью не переворачивается");
        assert_eq!(c.base_path, "", "чужой путь из поля в карточку не попадает");

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        let back: Cfg = toml::from_str(&text).expect("файл после записи разбирается");
        assert!(!back.current().base_here, "и после перечитывания топология та же:\n{text}");
        assert_eq!(back.current().base_path, "", "и пути в файле не появилось:\n{text}");
    });
}

/// Задача 16 плана «Интерфейс»: переключатель «Это соединение» у карточки —
/// `set_role` пишет ОДИН ключ (`role`) именованной карточки, тем же приёмом,
/// что `set_profile`. Сосед («Ромашка») — лучшее доказательство, что правка
/// не перерисовала файл целиком: его блок остаётся в тексте словом в слово.
#[test]
fn switching_the_role_writes_one_key_and_leaves_the_neighbours_alone() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);

        set_role(cx, "Buh", "dial").unwrap();

        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().role().unwrap(), "dial");
        assert!(std::fs::read_to_string(&path).unwrap().contains("Ромашка"), "сосед на месте");
    });
}

/// Critical ревью всей ветки, вторая половина: запомненный партнёр не переживает смену роли или режима — и человек об этом слышит.
///
/// Падало так: точечные писатели не касались `partners.toml` вовсе, и карточка, перещёлкнутая на «Принимаю подключения», звонила при
/// следующем запуске по записанному адресу — прямо против спеки контракта («Принимающая не звонит никогда, даже зная адрес»).
#[test]
fn switching_the_role_or_the_mode_forgets_where_the_card_was_calling() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().role = "dial".into();
        with_params_file(ui_of(cx));
        let id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        access_of(ui_of(cx), "Buh");
        crate::gui::save::reread_partners(cx);
        assert!(
            crate::gui::enrollment(cx).partners.iter().any(|(c, _)| c == &id),
            "фикстура: партнёр записан, карточке есть куда возвращаться"
        );

        set_role(cx, "Buh", "accept").unwrap();

        let partners = crate::enrolled::Partners::open(ui_of(cx).kit.state()).unwrap();
        assert!(partners.of(&id).is_none(), "принимающая карточка звонить не вправе — записи о партнёре больше нет");
        assert!(crate::gui::enrollment(cx).partners.iter().all(|(c, _)| c != &id), "и снимок окна её больше не числит");
        assert!(
            journal_lines(cx).iter().any(|l| l.text.contains("больше не помнит")),
            "потерю возврата человек слышит словами: {:?}",
            journal_lines(cx)
        );
        let book = crate::enrolled::Book::open(ui_of(cx).kit.state()).unwrap();
        assert_eq!(book.of(&id).len(), 1, "а выданные человеком разрешения переключатель не трогает: их видно списком, и они не врут");

        // То же у режима: карточка подключается уже не туда, где её помнят.
        crate::enrolled::Partners::open(ui_of(cx).kit.state())
            .unwrap()
            .remember(&id, &crate::enrolled::Partner { key: iroh::SecretKey::generate().public(), relay: None, direct: vec![] })
            .unwrap();
        set_mode(cx, "Buh", "local").unwrap();
        let partners = crate::enrolled::Partners::open(ui_of(cx).kit.state()).unwrap();
        assert!(partners.of(&id).is_none(), "смена режима — та же потеря возврата, и тоже не молчком");
    });
}

/// Переключатель, поставленный туда, где он и стоял, ничего не теряет и ничего не говорит — даже когда в файле на этом месте ПУСТО.
///
/// Падало так (Important повторного ревью всей ветки): забывание шло по СЫРОМУ полю. Роль во всём продукте читают через `role()`, где
/// пустое значит «принимаю» (умолчание владельца 3.11), — значит карточка без ключа `role` плюс щелчок «Принимаю подключения» это тот же
/// самый выбор. А по строкам «» и «accept» выглядели переменой: партнёр забывался, и человеку ГРОМКОЙ строкой говорилось, что возврат
/// потерян, при том что он ничего не менял и терять было нечего. У режима тот же случай: вопрос у него один — всё на одной машине или нет,
/// — и «» с «tunnel» для всех его читателей одно и то же.
#[test]
fn a_switch_put_back_where_it_already_stood_loses_nothing_and_says_nothing() {
    for (field, from, to) in [("role", "", "accept"), ("mode", "", "tunnel")] {
        in_app(|cx| {
            match field {
                "role" => ui_of(cx).cfg.current_mut().role = from.into(),
                _ => ui_of(cx).cfg.current_mut().mode = from.into(),
            }
            with_params_file(ui_of(cx));
            let id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
            crate::enrolled::Partners::open(ui_of(cx).kit.state())
                .unwrap()
                .remember(&id, &crate::enrolled::Partner { key: iroh::SecretKey::generate().public(), relay: None, direct: vec![] })
                .unwrap();
            crate::gui::save::reread_partners(cx);

            match field {
                "role" => set_role(cx, "Buh", to).unwrap(),
                _ => set_mode(cx, "Buh", to).unwrap(),
            }

            let partners = crate::enrolled::Partners::open(ui_of(cx).kit.state()).unwrap();
            assert!(partners.of(&id).is_some(), "«{field}»: выбор тот же — партнёру незачем уходить");
            assert!(crate::gui::enrollment(cx).partners.iter().any(|(c, _)| c == &id), "«{field}»: и снимок окна его числит");
            let lines = journal_lines(cx);
            assert!(
                !lines.iter().any(|l| l.text.contains("больше не помнит")),
                "«{field}»: человеку не говорят о потере, которой не было: {lines:?}"
            );
        });
    }
}

/// Неизвестное значение роли — отказ словами ДО записи, тем же приёмом, что
/// `set_profile` проверяет `toolset()` через пробный `Connection`.
#[test]
fn switching_to_an_unknown_role_is_refused_and_touches_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = set_role(cx, "Buh", "мусор").unwrap_err();

        // Тот же снимок хвоста и по тому же доводу, что у профиля выше.
        assert!(e.contains("не распознано, как подключается это соединение"), "{e}");
        assert!(!e.contains("role") && !e.contains("accept"), "ни ключа toml, ни его значений: {e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
    });
}

/// `set_base_here` пишет ОДИН ключ (`base_here`) именованной карточки, и
/// состав полей (`panel::shown_fields`) обязан поменяться сразу — брифа
/// задачи 16: «перечитай соединение после записи, а не держи старое».
#[test]
fn switching_the_topology_changes_which_fields_the_card_shows() {
    in_app(|cx| {
        with_params_file(ui_of(cx));

        set_base_here(cx, "Buh", false).unwrap();

        let c = ui_of(cx).cfg.by_name("Buh").unwrap();
        assert!(!panel::shown_fields(c).contains(&"base_path"), "база на той стороне — поля базы ушли");
    });
}

/// Зеркало теста выше: обратное переключение возвращает поля базы, и сосед
/// по-прежнему не тронут.
#[test]
fn switching_the_topology_back_restores_the_base_fields_and_leaves_the_neighbour() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            base_here: false,
            ..current
        });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);

        set_base_here(cx, "Buh", false).unwrap();
        set_base_here(cx, "Buh", true).unwrap();

        let c = ui_of(cx).cfg.by_name("Buh").unwrap();
        assert!(panel::shown_fields(c).contains(&"base_path"), "база снова здесь — поля базы вернулись");
        assert!(!ui_of(cx).cfg.by_name("Ромашка").unwrap().base_here, "соседняя карточка не тронута");
        assert!(std::fs::read_to_string(&path).unwrap().contains("Ромашка"), "сосед на месте");
    });
}

/// **Этот тест — переписанный**, и прежде он держал обратное правило:
/// назывался `the_developer_profile_without_a_sources_folder_is_refused_before_the_write`
/// (Important 2 ревью всей ветки, случай первый) и утверждал, что профиль
/// «Разработчик» при пустой папке ОТКАЗЫВАЕТ до записи, файла не пишет и
/// профиля в памяти не меняет.
///
/// Решение владельца 23.11 отменило само правило: полнота — вопрос ДЕЙСТВИЯ,
/// а не записи (`Connection::validate`, её докстрока). Отказ доставался
/// человеку, который всего лишь выбирал профиль в списке посреди настройки,
/// и называл поле именем, исчезающим в тот же миг, когда требование будет
/// выполнено («Папка документов» → «Папка исходников»).
#[test]
fn the_developer_profile_is_written_even_while_the_sources_folder_is_empty() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().project = String::new();
        with_params_file(ui_of(cx));

        set_profile(cx, "Buh", "developer").expect("выбор профиля — не повод отказывать за пустую клетку рядом");

        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        assert_eq!(
            crate::access::granted_here(&state, &card).unwrap(),
            crate::access::Profile::Developer.abilities().unwrap(),
            "права выданы, хотя каталог проекта ещё пуст"
        );
        // Папка от этого не перестала быть нужной — её спрашивает дело, и
        // спрашивает той единственной мерой, которой окно подсвечивает поле.
        assert_eq!(crate::need::missing(crate::need::Deed::Dump, ui_of(cx).cfg.by_name("Buh").unwrap()), vec![crate::need::Field::Project]);
    });
}

/// Ось «где база» переключается ВСЕГДА, даже если карточка от этого станет
/// неполной — именно этот щелчок и открывает поля, которыми её дополняют
/// (правка 2 повторного ревью волны, решение ведущего). С 23.11 это уже не
/// исключение для одной оси, а общее правило всех писателей: записи полнота
/// не указ (решение владельца, довод у `Connection::validate`), и своей
/// оговорки в `breaks_connection` этой оси больше не нужно.
///
/// **Этот тест — переписанный**, и прежде он держал обратное правило:
/// назывался `saying_the_base_is_here_with_no_base_path_is_refused_before_the_write`
/// (Important 2 ревью всей ветки, случай второй) и утверждал, что
/// `set_base_here(…, true)` при пустом пути ОТКАЗЫВАЕТ про `base_path`, файла
/// не пишет и топологию в памяти не меняет. Ревью волны нашло цену того
/// правила: поля пути при базе на той стороне на экране нет вовсе
/// (`panel::shown_fields`), оно появляется только ПОСЛЕ переключения, — то
/// есть пара запирала себя сама, и перенести базу на свою машину из окна было
/// нельзя. Отказ называл поле, которого экран не показывает, — тот же разряд,
/// что Critical 1 этой волны.
#[test]
fn saying_the_base_is_here_always_works_because_it_is_what_opens_the_base_fields() {
    in_app(|cx| {
        {
            let c = ui_of(cx).cfg.current_mut();
            c.base_here = false;
            c.base_path = String::new();
        }
        with_params_file(ui_of(cx));
        assert!(
            !crate::gui::panel::shown_fields(ui_of(cx).cfg.current()).contains(&"base_path"),
            "поля пути на экране нет — его и нечем заполнить"
        );

        set_base_here(cx, "Buh", true).unwrap();

        assert!(ui_of(cx).cfg.by_name("Buh").unwrap().base_here, "топология переключилась в памяти");
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("base_here = true"), "и на диске:\n{text}");
        // И вот теперь поле есть — им карточку и дополняют.
        assert!(crate::gui::panel::shown_fields(ui_of(cx).cfg.current()).contains(&"base_path"), "щелчок открыл поле пути к базе");
        // Карточка при этом неполна, и это законно — но негодной её неполнота
        // больше не делает (23.11): о нехватке говорит дело и замок
        // (`need::missing`), а годность значений у карточки цела.
        assert!(ui_of(cx).cfg.current().validate().is_ok(), "неполнота — не негодность: {:?}", ui_of(cx).cfg.current().validate());
        assert!(
            crate::need::missing(crate::need::Deed::Serve, ui_of(cx).cfg.current()).contains(&crate::need::Field::BasePath),
            "а нехватку видно у дела — в том самом поле, которое открыл щелчок"
        );
    });
}

/// Обратный ход той же проверки — и он важнее прямого: отказываем ТОЛЬКО за
/// свою порчу. Свежая карточка стоит с пустыми полями, и безусловная
/// проверка запирала бы на ней ВСЕ переключатели, отказывая про поле,
/// которого человек ещё не заполнял. Выбор профиля на свежем комплекте
/// обязан срабатывать.
///
/// С 23.11 свежая карточка ГОДНА (полнота у записи больше не спрашивается),
/// и прежнее утверждение «она негодна ещё до щелчка» снято как неверное.
/// «Своя порча» от этого не осталась без сторожа: негодное ЗНАЧЕНИЕ в
/// карточке — чужая правка файла руками, и ей посвящён
/// `a_card_with_a_value_from_a_hand_edited_file_still_switches` ниже.
#[test]
fn a_fresh_card_with_empty_fields_still_switches() {
    in_app(|cx| {
        let fresh = add_connection(ui_of(cx), "accept").unwrap();
        assert!(ui_of(cx).cfg.by_name(&fresh).unwrap().validate().is_ok(), "пустые поля свежей карточки — не негодность");

        set_profile(cx, &fresh, "developer").unwrap();
        set_base_here(cx, &fresh, false).unwrap();
        set_role(cx, &fresh, "dial").unwrap();

        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name(&fresh).unwrap().id();
        assert_eq!(crate::access::granted_here(&state, &card).unwrap(), crate::access::Profile::Developer.abilities().unwrap());
        assert!(!ui_of(cx).cfg.by_name(&fresh).unwrap().base_here);
        assert_eq!(ui_of(cx).cfg.by_name(&fresh).unwrap().role, "dial");
    });
}

/// «Уже негодная карточка переключателю не укор» — вторая половина правила
/// `breaks_connection`, и с 23.11 единственная, которую можно замерить:
/// негодное значение приходит правкой файла руками (окно такого не рождает —
/// все ответы карточки выбираются из её же списков). Человек, щёлкнувший
/// переключателем, чужой опечатки не вносил, и отказывать ему за неё значило
/// бы запирать единственное место, где он эту карточку ещё может поправить.
#[test]
fn a_card_with_a_value_from_a_hand_edited_file_still_switches() {
    in_app(|cx| {
        // Так выглядит файл, правленный руками: вид конфигурации назван словом,
        // которого программа не знает.
        ui_of(cx).cfg.current_mut().configuration = "бухгалтерия".into();
        with_params_file(ui_of(cx));
        assert!(ui_of(cx).cfg.current().validate().is_err(), "карточка и правда негодна — но не по нашей вине");

        set_profile(cx, "Buh", "developer").expect("за чужую опечатку щелчок не наказывают");

        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        assert_eq!(crate::access::granted_here(&state, &card).unwrap(), crate::access::Profile::Developer.abilities().unwrap());
    });
}

/// Important 3 ревью всей ветки: ребёнок моста берёт набор инструментов из
/// общей ячейки сеанса (`bridge::mcp_command` на `Session::cfg_now`), и
/// точечный писатель туда не толкал ничего — смена профиля не сужала набор
/// у УЖЕ РАБОТАЮЩЕГО агента. Пока окно прятало себя по потере фокуса, это
/// пряталось за перечитыванием файла на следующем показе; задача 12
/// автоскрытие убрала.
#[test]
fn changing_the_profile_tells_the_live_session_to_rebuild() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let before = conn(cx).session.as_ref().unwrap().generation_for_test();

        set_profile(cx, "Buh", "developer").unwrap();

        assert_ne!(
            conn(cx).session.as_ref().unwrap().generation_for_test(),
            before,
            "права сменились — сеансу велено пересобрать ребёнка, иначе он доживёт со старым набором инструментов"
        );
        // Параметры при этом не тронуты ни одним полем: набор живёт в книге рёбер, и толкать в ячейку нечего.
        assert_eq!(conn(cx).session.as_ref().unwrap().cfg_now(), ui_of(cx).cfg, "ячейка параметров этой правкой не переписывается");
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

/// И зеркало: выдача прав НЕтекущей карточке сеансу не про что — ребёнок поднят по текущей одной, и пересобирать его незачем.
///
/// Чем опасен случай: сказать «пересобрать» дёшево, и соблазн дёрнуть это на любой выдаче велик. Но пересборка роняет живого
/// ребёнка и обрывает работу агента — делать это из-за правки соседней базы значит наказывать за чужую настройку.
#[test]
fn granting_rights_on_another_card_does_not_disturb_the_live_session() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let s = doomed_session(ui_of(cx));
        conn_of(cx, |d| d.session = Some(s));
        let before = conn(cx).session.as_ref().unwrap().generation_for_test();

        set_profile(cx, "Ромашка", "developer").unwrap();

        assert_eq!(
            conn(cx).session.as_ref().unwrap().generation_for_test(),
            before,
            "ребёнок поднят по текущей карточке — правка соседней его не касается"
        );
        let state = ui_of(cx).kit.state().to_path_buf();
        let romashka = ui_of(cx).cfg.by_name("Ромашка").unwrap().id();
        assert_eq!(
            crate::access::granted_here(&state, &romashka).unwrap(),
            crate::access::Profile::Developer.abilities().unwrap(),
            "а права соседней карточке выданы"
        );
        let _ = conn_of(cx, |d| d.session.take()).unwrap().stop();
    });
}

/// Задача 2 плана «Карточка публикации и удаление», решение владельца 4.11
/// («давать, папку не трогать»): отказ по занятой текущей карточке говорит,
/// что сделать, а не просто «нельзя» — рядом есть кому стать текущим вместо
/// неё.
#[test]
fn deleting_the_current_card_is_refused_while_other_cards_exist() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        assert!(delete_blocked_reason(cx.global::<Ui>(), conn(cx), "Buh").unwrap().contains("подключите их к другой"));
    });
}

/// Последняя оставшаяся карточка остаётся удаляемой, даже будучи текущей —
/// иначе список застревал бы навсегда с одной записью, которую нельзя убрать.
#[test]
fn deleting_the_only_card_is_allowed_even_though_it_is_current() {
    let ui = Ui::for_test();
    with_params_file(&ui);
    assert_eq!(delete_blocked_reason(&ui, &LinkData::new(None), "Buh"), None);
}

/// Отказ во время идущей операции, проверки или публикации называет, ЧТО
/// именно идёт, — тем же словом, что и `tray::busy_now_word` (ruling задачи
/// 2: второй такой фразы не заводим). Карточка здесь НЕ текущая («Ромашка»),
/// чтобы занятость сама по себе доказывала этот отказ, а не соседнюю
/// проверку «текущая при живых соседях».
#[test]
fn deleting_anything_is_refused_while_an_operation_is_running() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let now = Instant::now();
        conn_of(cx, |d| {
            d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false })
        });
        assert!(delete_blocked_reason(cx.global::<Ui>(), conn(cx), "Ромашка").unwrap().contains("операция"));
        conn_of(cx, |d| d.progress = None);
        // Minor 8 ревью круга починки 1: третья ветвь занятости (`conn(cx).busy`,
        // «проверка») тоже обязана отказывать — до этой правки из трёх ветвей
        // `tray::mode_change_blocked` проверялись только две.
        conn_of(cx, |d| d.busy = Some(Busy::Project));
        assert!(delete_blocked_reason(cx.global::<Ui>(), conn(cx), "Ромашка").unwrap().contains("проверка"));
        conn_of(cx, |d| d.busy = None);
        conn_of(cx, |d| d.publishing = Some(now));
        assert!(delete_blocked_reason(cx.global::<Ui>(), conn(cx), "Ромашка").unwrap().contains("публикация базы"));
    });
}

/// Карточки с этим именем нет ни в списке, ни на диске — отказ называет имя,
/// тем же приёмом, что и остальные писатели (`connection_named`).
#[test]
fn deleting_a_card_that_is_not_in_the_list_is_refused_by_name() {
    let ui = Ui::for_test();
    with_params_file(&ui);
    let e = delete_blocked_reason(&ui, &LinkData::new(None), "Ромашка").unwrap();
    assert!(e.contains("Ромашка"), "{e}");
}

/// Important 3 ревью круга починки 1: пустой корневой `current` — законный
/// вид файла (блоки без строки `current` в корне), и тогда текущее — первое
/// соединение списка (`Cfg::current()`), а НЕ «карточки с именем „“». Сравнение
/// `ui.cfg.current == name` этого не видело бы и молча пропускало бы
/// предусловие «карточка текущая, а рядом есть другие» ровно в этом законном
/// виде файла — удаление первой (фактически текущей, с живым сеансом)
/// карточки проходило бы в обход отказа.
#[test]
fn deleting_the_first_card_is_blocked_when_the_root_current_is_legitimately_empty() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        ui_of(cx).cfg.current = String::new();
        assert_eq!(ui_of(cx).cfg.current().name, "Buh", "фикстура: пустой корень — текущее первое, по правилу Cfg::current()");
        assert!(delete_blocked_reason(cx.global::<Ui>(), conn(cx), "Buh").unwrap().contains("подключите их к другой"));
    });
}

/// Удаление НЕтекущей карточки при живом соседе: вырезается ровно её блок, а
/// шифртекст соседа (ещё держащей базу карточки) не трогается ни байтом —
/// `cfg::remove_named` режет текст хирургически (`toml_render::remove_at`),
/// а не перерисовывает файл по памяти (той же защиты ради, что у `set_named`
/// — см. его докстроку).
#[test]
fn deleting_a_card_writes_the_file_without_its_block_and_keeps_the_others() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        ui_of(cx).cfg = cfg::cfg_with(&["Buh", "Ромашка"]);
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        std::fs::write(&path, ui_of(cx).cfg.render(&store).unwrap()).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let staying_password =
            common::toml_render::get_in(&before, cfg::CONNECTION, 0, "db_password").expect("у оставшейся карточки есть пароль");

        delete_connection(cx, "Ромашка").unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 1, "блок удалённой карточки ушёл:\n{after}");
        assert!(!after.contains("Ромашка"), "имени удалённой карточки в файле не осталось:\n{after}");
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 0, "db_password").as_deref(),
            Some(staying_password.as_str()),
            "шифртекст оставшейся карточки не тронут ни байтом:\n{after}"
        );
        assert_eq!(ui_of(cx).cfg.connections.len(), 1);
        assert!(ui_of(cx).cfg.by_name("Ромашка").is_none(), "и в памяти карточки больше нет");
        assert_eq!(ui_of(cx).cfg.current, "Buh", "удалили не текущую — текущее соединение не тронуто");
        assert!(
            journal_lines(cx)
                .iter()
                .any(|l| l.kind == Kind::Ok && l.text == "Соединение «Ромашка» удалено. Папка и база остались на месте"),
            "{:?}",
            journal_lines(cx)
        );
    });
}

/// Последняя карточка — особый случай: в файле не остаётся ни одного блока,
/// и корневой `current` обязан стать пустым тем же текстовым приёмом, что
/// пишет непустое имя у `save::connect_agents` (`toml_render::set`, секция `""`).
/// `cfg::remove_named` корневой `current` нарочно не трогает (её докстрока) —
/// решение, что станет текущим, за вызывающим, и здесь оно одно: «никого».
#[test]
fn deleting_the_only_card_leaves_a_file_with_no_connections_and_an_empty_current() {
    in_app(|cx| {
        with_params_file(ui_of(cx));

        delete_connection(cx, "Buh").unwrap();

        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 0, "блоков не осталось:\n{after}");
        assert!(after.contains("current = \"\""), "{after}");
        assert!(ui_of(cx).cfg.connections.is_empty(), "и в памяти список пуст");
        assert_eq!(ui_of(cx).cfg.current, "");
    });
}

/// Удаление ПОСЛЕДНЕЙ карточки обязано сперва попытаться погасить свою
/// публикацию (`ops_host::stop_own_publication` со снимком СТАРОГО `Cfg`,
/// `super::quiet_ctx_with`) ДО записи файла. Critical 1 ревью круга починки
/// 1 (решение ведущего): на отказе гашения удаление теперь САМО отказывает
/// и файла не трогает вовсе — удаление последней карточки уносит из
/// `ui.cfg` путь и порт, по которым `publication::Paths::of` находит свой
/// httpd, и без настроек ни выключение (`link.rs`), ни выход (`mod.rs::quit`)
/// больше не смогут повторить гашение никогда; процесс осиротел бы до
/// перезагрузки машины. В каталоге теста нет ни httpd, ни платформы 1С,
/// поэтому здесь измеряется, а не угадывается, что ответит настоящая
/// попытка на этой машине (приём, уже живущий в
/// `ops_host::tests::leaving_stops_our_own_httpd_and_never_someone_elses`), и
/// проверяется согласие этого ответа с решением `delete_connection` —
/// включая то, что отказ не меняет НИ файл, НИ память, НИ признак.
#[test]
fn deleting_the_only_card_refuses_when_its_own_publication_cannot_be_stopped() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        conn_of(cx, |d| d.raised_publication = true);
        let old_cfg = ui_of(cx).cfg.clone();
        let probe = crate::ops_host::stop_own_publication(&super::quiet_ctx_with(ui_of(cx), old_cfg));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let result = delete_connection(cx, "Buh");

        match probe {
            Err(_) => {
                let err = result.unwrap_err();
                assert!(err.contains("HTTP-сервис"), "{err}");
                assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ — файл не тронут ни байтом");
                assert_eq!(ui_of(cx).cfg.connections.len(), 1, "и в памяти карточка на месте");
                assert!(conn(cx).raised_publication, "признак остаётся — повторит выключение или выход, пока настройки целы");
            }
            Ok(true) => {
                result.unwrap();
                assert!(!conn(cx).raised_publication, "настоящая удача снимает признак");
            }
            Ok(false) => {
                result.unwrap();
                assert!(conn(cx).raised_publication, "«не наша публикация» признак не трогает");
            }
        }
    });
}

/// Important 4 ревью круга починки 1 — отдельный тест на УДАЧНУЮ ветвь, не
/// зависящий от того, есть ли на машине httpd и платформа: публикация «на
/// вашем веб-сервере» отдаёт `Ok(false)` первой же строкой
/// `stop_own_publication`, до какого-либо похода на диск. Удаление последней
/// карточки в этом случае обязано пройти (гасить нечего, но это НЕ отказ) —
/// упади эта проверка в «последняя карточка всегда отказывает» по ошибке
/// Critical 1, тест поймал бы это: `.unwrap()` ниже паникует.
#[test]
fn deleting_the_only_card_still_succeeds_when_the_publication_is_not_ours() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().publication = "webserver".into();
        with_params_file(ui_of(cx));
        conn_of(cx, |d| d.raised_publication = true);

        delete_connection(cx, "Buh").unwrap();

        let after = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 0, "{after}");
        assert!(conn(cx).raised_publication, "Ok(false) — «не наша публикация» — признак не трогает");
    });
}

/// Important 2 ревью круга починки 1: гашение зовётся ТОЛЬКО когда признак
/// `LinkData::raised_publication` поднят — тем же счётом, что у обоих соседних
/// вызывающих (`mod.rs::quit`, `tray::publication_after_connect`:
/// `stop_old = base_changed && raised_publication`). Признак здесь ложный —
/// мы публикацию не поднимали, — и, не будь гейта, вызов упёрся бы в
/// отсутствующий `bin/httpd.exe` этой машины и, по Critical 1, ОТКАЗАЛ бы в
/// удалении там, где отказывать не из чего: гасить нечего, потому что мы
/// ничего и не поднимали.
#[test]
fn deleting_the_only_card_skips_the_cleanup_when_we_never_raised_a_publication() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        conn_of(cx, |d| d.raised_publication = false);

        delete_connection(cx, "Buh").unwrap();

        assert!(!journal_lines(cx).iter().any(|l| l.text.contains("HTTP-сервис")), "гасить нечего — молчим: {:?}", journal_lines(cx));
    });
}

/// Important 2 ревью всей ветки: находки про непрочитанный шифртекст уходят
/// ВМЕСТЕ с карточкой — там же, где она уходит из списка, и тем же приёмом,
/// что у соседей (`save_host` чистит свои, `rename` везёт их за новым
/// именем). Без этого комплект с чужой машины вёл человека в тупик:
/// пароль единственной карточки не открылся, карточку удалили, окно
/// показало онбординг, человек нажал ответ — и `add_connection` отказал
/// словами «у карточки «Buh» пароль зашифрован… — откройте её в окне и
/// введите заново» про карточку, которой больше нет и открыть которую
/// негде. Онбординг был тупиком.
#[test]
fn deleting_a_card_takes_its_unreadable_secrets_with_it() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        ui_of(cx).cfg.undecryptable = vec![cfg::Undecryptable::new("Buh", "db_password"), cfg::Undecryptable::new("Buh", "db_password")];

        delete_connection(cx, "Buh").unwrap();

        assert!(ui_of(cx).cfg.undecryptable.is_empty(), "находки удалённой карточки сняты: {:?}", ui_of(cx).cfg.undecryptable);
        // И онбординг на опустевшем списке больше не тупик: ответ заводит
        // карточку. Здесь лечилось ДВА барьера подряд — снятая выше находка
        // (`add_connection`, ветвь `disk_count == 0`, отказывала словами про
        // карточку, которой уже нет) и полнота полей новой карточки: она
        // становится текущей на пустом списке, и `Cfg::validate` отказывал про
        // `base_path`. Второй лечит `validate_list` (решение ведущего, вторая
        // волна) — заведение карточки спрашивает только правила списка.
        let fresh = add_connection(ui_of(cx), "accept").unwrap();
        assert_eq!(ui_of(cx).cfg.by_name(&fresh).expect("карточка заведена").role, "accept");
    });
}

/// Находки СОСЕДНЕЙ карточки удаление не трогает — иначе оно молча сказало
/// бы, что чужая беда прошла сама, и показ окна перестал бы о ней
/// предупреждать (тот же довод, по которому `save_host` чистит только свои).
#[test]
fn deleting_a_card_leaves_the_neighbours_unreadable_secrets_alone() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        ui_of(cx).cfg.undecryptable =
            vec![cfg::Undecryptable::new("Buh", "db_password"), cfg::Undecryptable::new("Ромашка", "db_password")];

        delete_connection(cx, "Ромашка").unwrap();

        assert_eq!(ui_of(cx).cfg.undecryptable, vec![cfg::Undecryptable::new("Buh", "db_password")]);
    });
}

/// Minor 4 ревью всей ветки: `set_keys` стал единственным писателем шести
/// ключей, и молчаливый промах в `apply_parsed` означал бы «файл записан, а
/// память — нет». Промах громкий: ключ, разобранный `parse_key` и забытый
/// здесь, паникует у разработчика на первом же прогоне, а не расходится с
/// диском у человека в окне.
#[test]
#[should_panic(expected = "apply_parsed")]
fn a_key_parsed_but_not_applied_panics_instead_of_silently_missing() {
    let mut c = Connection::default();
    apply_parsed(&mut c, "седьмой_ключ", &KeyValue::Str("что-нибудь".into()));
}

/// Minor 7 ревью круга починки 1 (решение ведущего): «последняя карточка»
/// для правки корневого `current` в ФАЙЛЕ решается по тексту, который
/// сейчас пишем (`toml_render::count` после `remove_named`), а не по списку
/// в памяти (`is_last_connection` — он про предусловие, про то, что видит
/// человек в окне). Здесь в памяти известна только «Buh» (значит,
/// предусловие это пропускает как «последнюю»), но в файле на диске уже
/// лежит ВТОРОЙ блок, дописанный рукой после загрузки и `ui.cfg` неизвестный
/// — после вырезания «Buh» он остаётся, и корневой `current` не обязан
/// стать пустым: блок, на который можно ссылаться, в тексте есть.
#[test]
fn deleting_the_last_known_card_does_not_blank_current_when_a_hand_added_block_remains() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let current = ui_of(cx).cfg.current().clone();
        let mut hand = ui_of(cx).cfg.clone();
        hand.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        std::fs::write(&path, hand.render(&store).unwrap()).unwrap();
        assert!(is_last_connection(ui_of(cx)), "в памяти известна только «Buh» — предусловие её видит последней");

        delete_connection(cx, "Buh").unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(common::toml_render::count(&after, cfg::CONNECTION), 1, "рукописный блок остался на месте:\n{after}");
        assert!(!after.contains("current = \"\""), "в тексте остался настоящий блок — корень не обязан стать пустым:\n{after}");
    });
}

/// Отказанное удаление не трогает файл ни байтом — сравнение всего текста,
/// не отдельных строк: любая случайная правка (лишний перевод строки,
/// переставленный ключ) обязана провалить этот тест.
#[test]
fn a_refused_delete_leaves_the_file_byte_for_byte() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Ромашка".into(),
            project: "C:\\proj\\Ромашка".into(),
            ..current
        });
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let err = delete_connection(cx, "Buh").unwrap_err();

        assert!(err.contains("подключите их к другой"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ — файл не тронут ни байтом");
        assert_eq!(ui_of(cx).cfg.connections.len(), 2, "и в памяти ничего не исчезло");
    });
}

/// Книга допуска и партнёр одной карточки — фикстура для двух тестов ниже:
/// зачисленная сторона, живой выданный код и запомненный партнёр. Все трое
/// ключуются КЛЮЧОМ карточки (`cfg::CardId`), а не именем, которое человек
/// правит.
fn access_of(ui: &Ui, card: &str) -> (iroh::EndpointId, crate::ticket::Ticket) {
    let id = ui.cfg.by_name(card).expect("карточка фикстуры").id();
    let key = iroh::SecretKey::generate().public();
    let ticket = crate::ticket::Ticket::issue(key, None, vec![]).unwrap();
    let mut book = crate::enrolled::Book::open(ui.kit.state()).unwrap();
    book.enroll(&id, key, "Бухгалтер", true, crate::wire::Side::WithAgents, None).unwrap();
    // Код выдаётся той же дорогой, какой его пишет продукт (`access::issue_code`): с задачи 3 он лежит недородившимся ребром книги
    // доступа, а не записью книги зачислений.
    let c = ui.cfg.by_name(card).expect("карточка фикстуры");
    crate::access::issue_code(
        ui.kit.state(),
        crate::access::base_for_test(ui.kit.state(), &id),
        // Тем же ответчиком, каким набор у кода складывает ПРОДУКТ (`codes`): набор у кода — это набор, который получит вошедший,
        // то есть СТОРОНА, и спрашивать о нём «можно ли мне» значило бы мерить не то, что достанется ей.
        crate::access::to_a_party(&c.project),
        &ticket.secret,
        ticket.until,
    )
    .unwrap();
    crate::enrolled::Partners::open(ui.kit.state())
        .unwrap()
        .remember(&id, &crate::enrolled::Partner { key, relay: None, direct: vec![] })
        .unwrap();
    (key, ticket)
}

/// Переименование больше НИЧЕГО не уносит за собой — и именно это проверяется.
///
/// **Чем куплен этот тест.** На месте него стоял обратный: он стерёг переезд книги допуска и партнёров за новым именем карточки
/// (`access_follows_rename`), потому что оба файла ключевались ИМЕНЕМ. Переезд работал, но держался на памяти каждого будущего писателя:
/// забыл позвать — и переименование снова осиротляет все зачисления разом. Решение владельца 10.11 закрыло корень: карточка названа
/// ключом, которого человек не правит (`cfg::CardId`), и переименование её больше не касается.
///
/// Поэтому утверждение сменило знак. Прежнее («зачисления переехали под новое имя») нечем проверить: ни одно хранилище имён больше не
/// знает. Новое сильнее: имя сменилось, а допуск, выданный код и партнёр остались на том же ключе — то есть переименование перестало
/// быть опасным действием, а не стало аккуратно убираемым.
#[test]
fn renaming_a_card_keeps_its_access_because_the_key_does_not_change() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        let (key, ticket) = access_of(ui_of(cx), "Buh");

        rename(ui_of(cx), "Buh", "Ромашка").unwrap();

        assert_eq!(ui_of(cx).cfg.by_name("Ромашка").unwrap().id(), id, "ключ карточки переименование не меняет — на этом всё и держится");
        let book = crate::enrolled::Book::open(ui_of(cx).kit.state()).unwrap();
        assert_eq!(book.of(&id).len(), 1, "зачисление осталось на своём ключе: везти его за именем больше не надо");
        assert_eq!(
            crate::access::awaiting(ui_of(cx).kit.state(), &ticket.secret, std::time::SystemTime::now()).unwrap(),
            crate::access::Awaiting::Base(crate::access::base_for_test(ui_of(cx).kit.state(), &id)),
            "и выданный код называет ту же информационную базу, что до переименования"
        );
        let partners = crate::enrolled::Partners::open(ui_of(cx).kit.state()).unwrap();
        assert_eq!(partners.of(&id).unwrap().key, key, "возвращаться карточке есть куда, и это не зависело от её имени");
        // И снимок окна находит партнёра под тем же ключом — то есть «Подключиться» в переименованной карточке ведёт туда же, куда вело.
        // Перечтение здесь своё: `rename` его больше не делает, и это правильно — менять в снимке нечего.
        crate::gui::save::reread_partners(cx);
        assert_eq!(
            crate::gui::enrollment(cx).partners.first().map(|(card, _)| card.clone()),
            Some(id),
            "снимок окна о карточке того же ключа: {:?}",
            crate::gui::enrollment(cx).partners
        );
    });
}

/// Заведённая в окне карточка носит СВОЙ ключ, а не отпечаток своего имени.
///
/// **Утверждение узкое нарочно, и вот почему.** Ключ, выведенный из имени, принадлежит имени, а имя в этом продукте переходит от карточки
/// к карточке: человек переименовал одну и занял освободившееся имя другой. Пока ключ новой карточки — отпечаток её имени, всякий, кто
/// позже выведет ключ из того же слова, попадёт в неё: сегодня это блок, дописанный в файл руками, завтра — любой новый писатель, который
/// про разницу не знает. Свой ключ с рождения убирает саму зависимость от слова, а не отдельный путь к беде.
///
/// Сравнение именно с `CardId::from_name`: оно краснеет ровно на подмене «давать выведенный вместо своего» и ни на чём больше.
#[test]
fn a_card_created_in_the_window_carries_a_key_of_its_own() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let made = add_connection(ui_of(cx), "accept").unwrap();
        let id = ui_of(cx).cfg.by_name(&made).expect("карточка заведена").id();
        assert_ne!(id, crate::cfg::CardId::from_name(&made), "заведение пишет файл — выводить ключ из имени там незачем");
        // И он закреплён на диске тем же заходом: иначе следующее чтение вывело бы ключ заново, уже из имени.
        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(crate::cfg::FILE)).unwrap();
        assert!(
            text.contains(&format!("id = {:?}", id.as_str())),
            "ключ новой карточки лёг в файл сразу:
    {text}"
        );
    });
}

/// Освободившееся имя, занятое новой карточкой, НЕ достаёт ей чужие зачисления.
///
/// **Путь человека, а не абстрактное совпадение ключей** (находка проверки безопасности 10.11; достижимость подтверждена чтением кода,
/// первая оценка её занижала). Шаги ровно такие: к «Buh» зачислена сторона; человек переименовывает карточку — переименование
/// ЗАКРЕПЛЯЕТ в файле ключ, выведенный из слова «Buh», иначе зачисления осиротели бы; человек заводит новую карточку и называет её
/// «Buh», потому что имя освободилось, а освободившееся имя берут не задумываясь. Выводи новой карточке ключ из имени — и он совпал бы
/// с закреплённым: машина, которой разрешали доступ к ДРУГОЙ базе, оказалась бы допущена к этой, и человек об этом не узнал бы.
///
/// Чинится это не проверкой на совпадение, а тем, что заведение карточки даёт ей СВОЙ ключ сразу (`cfg::CardId::fresh`): заведение
/// пишет файл в том же заходе, значит выводить ключ там незачем. Проверка на совпадение действующих ключей при разборе остаётся второй
/// линией — на блок, дописанный в файл руками.
#[test]
fn a_freed_name_taken_by_a_new_card_does_not_inherit_its_enrolments() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let old_id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        let (party, _) = access_of(ui_of(cx), "Buh");

        rename(ui_of(cx), "Buh", "Ромашка").unwrap();
        let made = add_connection(ui_of(cx), "accept").unwrap();
        rename(ui_of(cx), &made, "Buh").unwrap();

        let fresh_id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        assert_ne!(fresh_id, old_id, "у новой карточки ключ СВОЙ, хотя имя то же, что было у переименованной");
        let book = crate::enrolled::Book::open(ui_of(cx).kit.state()).unwrap();
        assert!(book.of(&fresh_id).is_empty(), "новая карточка не получает чужих разрешений вместе с чужим именем");
        assert_eq!(book.of(&old_id).len(), 1, "а зачисление осталось у той карточки, которой его и давали");
        assert_eq!(book.of(&old_id)[0].key, party);
        assert_eq!(ui_of(cx).cfg.by_name("Ромашка").unwrap().id(), old_id, "переименованная карточка при своём ключе");
    });
}

// Три строки висячей докстроки, оставшиеся тут от чужой правки («Удалённая
// карточка уносит с собой…», оборванное на полуслове «а»), сняты: тест про
// удаление карточки стоит ниже со своей целой докстрокой
// (`deleting_a_card_takes_its_enrolments_and_its_partner_with_it`), а здесь
// обрывок прилипал к соседу — ровно то, от чего правило про `//` и `///`.

/// **Разрешили НАБРАННОЙ командой — такт убирает из поля строку, которая уже
/// стала удостоверением** (главная находка ревью задачи 4, главный разряд
/// дефектов — «две меры на один вопрос»).
///
/// Правило здесь проверяется ОКОННОЕ, а не дисковое, и разница та самая, мимо
/// которой находка и проехала: сосед
/// (`panel::the_field_holds_the_invitation_not_the_credential_of_an_approved_client`)
/// зовёт перечитывание руками и потому стережёт, что ДИСК отдаёт правильный
/// ответ. А человек смотрит в живое окно, где перечитыванием правит такт, — и
/// такт прежде спрашивал «ответ у меня уже есть?» по ОДНОМУ значению снимка
/// (показанной строке), хотя одним походом к хранилищу едут два ответа: строка
/// поля и список одобренных.
///
/// Сценарий целиком: ключ выдан, строка в поле, человек отвечает «Разрешить»
/// не окном, а набранным `1c-connect allow` — отвечает поток двери
/// (`door::answer_for` → `enroll::Taken::apply` → `Keys::approve`), окна он не
/// трогает. На диске приглашение стало удостоверением клиента, а в поле со
/// значком копирования осталась живая строка: отдай её человек второму
/// клиенту, тот вошёл бы БЕЗ стука и получил бы ТОГО ЖЕ ребёнка (`http::Children`
/// ключуется отпечатком) — столкновение номеров JSON-RPC, ради которого спека и
/// завела ребёнка на клиента.
///
/// Одобрение здесь зовётся у самого хранилища: тем, чем кончается дорога
/// набранной команды, и ровно за спиной снимка — своей проводки у теста нет.
#[test]
fn the_tick_sees_an_approval_given_by_another_hand() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let id = ui_of(cx).cfg.current().id();
        let now = std::time::SystemTime::now();
        let keys = crate::agentkey::shared(ui_of(cx).kit.state()).expect("хранилище ключей этого каталога");

        // Приглашение попадает в поле тем же тактом, каким его кладёт живая программа.
        refresh_book_on_tick(cx, now);
        let (whose, shown) = crate::gui::enrollment(cx).agent_key.clone().expect("такт спросил про текущую карточку");
        assert_eq!(whose, id, "снимок держится вместе со своим хозяином");
        let invitation = shown.expect("первый ключ рождается сам, без действия человека").key;

        let print = crate::agentkey::fingerprint_of(&invitation);
        keys.approve(&print, &"Zed".into(), now).expect("свежее приглашение обязано одобряться");

        // Один такт — и оба ответа снимка про эту карточку сходятся с диском.
        refresh_book_on_tick(cx, now);
        assert_eq!(crate::gui::enrollment(cx).agent_key, Some((id.clone(), None)), "строка ушла с диска, и поле её больше не держит");
        let (card, clients) = crate::gui::enrollment(cx).agent_clients.clone().expect("второй ответ того же похода");
        assert_eq!(card, id, "и он про ту же карточку");
        let [client] = &clients[..] else {
            panic!("одобренный клиент стоит в списке «Кому разрешено»: {clients:?}")
        };
        assert_eq!(client.print, print, "и это тот клиент, которому ответили");

        // А это то, что человек ВИДИТ: ответчик поля — тот же, которого спрашивает отрисовка.
        let card = ui_of(cx).cfg.current().clone();
        let field = crate::gui::panel::local_access(cx.global::<Ui>(), crate::gui::enrollment(cx), &card, Some(7799), now)
            .expect("дорога у этой карточки работает");
        assert_eq!(field.key, None, "значка копирования над удостоверением клиента не бывает (спека, часть 5)");
        assert!(!field.address.is_empty(), "а адрес на месте: дорога-то работает");
    });
}

/// Строке, которой вышел срок, в поле места нет, и такт её оттуда убирает
/// (главная находка ревью задачи 1).
///
/// Проверяется ПЕРЕХОДОМ, а не снимком, собранным руками: миг приходит сверху
/// параметром, и прогон двигает его на сутки — ровно то, что делает с окном,
/// открытым дольше суток, сама жизнь. Протухшее поле при этом ПУСТЕЕТ, а не
/// наполняется новой строкой (решение владельца 10.12): саморождения на
/// протухании нет ни на одной из двух дорог.
#[test]
fn the_tick_empties_the_field_when_the_shown_string_runs_out() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let id = ui_of(cx).cfg.current().id();
        let now = std::time::SystemTime::now();
        let tomorrow = now + crate::ticket::LIFETIME + std::time::Duration::from_secs(1);

        refresh_book_on_tick(cx, now);
        assert!(crate::gui::enrollment(cx).agent_key.as_ref().is_some_and(|(_, shown)| shown.is_some()), "сперва в поле живая строка");

        refresh_book_on_tick(cx, tomorrow);
        assert_eq!(
            crate::gui::enrollment(cx).agent_key,
            Some((id, None)),
            "сутки прошли — в поле пусто: мёртвую строку со значком копирования не держат"
        );
    });
}

/// `Partners::forget` в продукте не звалась НИ РАЗУ. Удалили зовущую карточку —
/// программа при следующем запуске всё равно ей звонила: подъём звонков читает
/// `partners.toml`, а не настройки. И код, выданный удалённой карточке, по
/// книге жил ещё сутки, называя карточку, которой в настройках нет.
#[test]
fn deleting_a_card_takes_its_enrolments_and_its_partner_with_it() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let id = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        let (_, ticket) = access_of(ui_of(cx), "Buh");
        let agent_key = crate::agentkey::Keys::open(ui_of(cx).kit.state()).unwrap().issue(&id).unwrap().key;

        delete_connection(cx, "Buh").unwrap();

        let book = crate::enrolled::Book::open(ui_of(cx).kit.state()).unwrap();
        assert!(book.of(&id).is_empty(), "зачисления удалённой карточки спрашивать больше нечем — они ушли с ней");
        assert_eq!(
            crate::access::awaiting(ui_of(cx).kit.state(), &ticket.secret, std::time::SystemTime::now()).unwrap(),
            crate::access::Awaiting::Unknown,
            "и код её не называет базу, которой в настройках уже нет"
        );
        assert!(
            crate::enrolled::Partners::open(ui_of(cx).kit.state()).unwrap().of(&id).is_none(),
            "партнёр ушёл вместе с карточкой — иначе программа звонит призраком при следующем запуске"
        );
        assert!(crate::gui::enrollment(cx).partners.is_empty(), "снимок окна перечитан: {:?}", crate::gui::enrollment(cx).partners);

        // Третья память, ключёванная карточкой. Без этой проверки строку чистки в
        // `access_follows_delete` сняли бы при следующей правке функции, и ничего
        // бы не покраснело (находка 3 ревью задачи 2).
        let keys = crate::agentkey::Keys::open(ui_of(cx).kit.state()).unwrap();
        let now = std::time::SystemTime::now();
        assert!(!keys.known(&id, now).unwrap(), "ключ для агента ушёл вместе с карточкой");
        assert_eq!(
            keys.knocking(&agent_key, now).unwrap(),
            crate::agentkey::Knock::Unknown,
            "и предъявившему его больше не называет карточку, которой нет"
        );
    });
}

/// Задача 4 плана «Карточка публикации и удаление»: `set_keys` — общее ядро,
/// на которое сведены `set_profile`/`set_role`/`set_mode`/`set_base_here`, на
/// несколько ключей зараз. Лучшее доказательство атомарности — оба ключа в
/// одном прочитанном и одном записанном тексте, а не два похода на диск
/// подряд (ровно та беда, которую эта задача закрывает у
/// `panel::set_card_topology_kind`).
#[test]
fn set_keys_writes_every_key_in_one_pass() {
    in_app(|cx| {
        with_params_file(ui_of(cx));

        set_keys(cx, "Buh", &[("role", "dial"), ("mode", "tunnel")]).unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("role = \"dial\"") && text.contains("mode = \"tunnel\""), "{text}");
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().role, "dial");
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().mode, "tunnel");
    });
}

/// Задача 12 «Карточка после живого прогона», находка владельца 9.11: его
/// последовательность была «Где база» → «На той стороне», затем «Это
/// соединение» → «Всё на одной машине» — и вышел локальный режим без единого
/// поля базы, с подписью «Эти поля заполняют на компьютере с базой», хотя в локальном
/// режиме той стороны не существует. Причина — `panel::set_card_topology_kind`
/// у ответа «Всё на одной машине» писала только `mode`, а `base_here`
/// оставался прежним (`false`) молча.
///
/// Лечит ровно то же правило, что уже закрыло пару `role`+`mode` у выхода из
/// локального режима (`set_keys_writes_every_key_in_one_pass`): обе оси
/// ответа «Это соединение» — одна запись через `set_keys`. Тест держит
/// именно эту пару ключей от того самого стартового состояния, в котором её
/// застал владелец (`base_here` уже сбито на `false` отдельным ответом «Где
/// база»), и смотрит на оба конца — файл и `ui.cfg` — тем же приёмом, что
/// `set_keys_writes_every_key_in_one_pass`.
#[test]
fn answering_one_machine_puts_the_base_here_too() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        set_base_here(cx, "Buh", false).unwrap();

        set_keys(cx, "Buh", &[("mode", "local"), ("base_here", "true")]).unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("mode = \"local\"") && text.contains("base_here = true"), "{text}");
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().mode, "local");
        assert!(ui_of(cx).cfg.by_name("Buh").unwrap().base_here, "файл и память согласны: база теперь здесь");
    });
}

/// Отказ общего ядра — за НЕГОДНОЕ ЗНАЧЕНИЕ, и он отказывает ДО какой-либо
/// записи: текст файла до и после совпадает побайтово.
///
/// **Этот тест — переписанный.** Прежде он держал тот же отказ на пустой
/// папке у профиля «Разработчик» (полнота), и решение владельца 23.11 эту
/// половину сняло. Осталась вторая, и `set_keys` — ровно та граница, ради
/// которой она и стоит: ключ и значение приходят СТРОКАМИ, и опечатка в
/// коде, который их складывает, иначе уехала бы на диск молча (из окна
/// значения приходят готовыми литералами списков, а `set_profile`/`set_role`/
/// `set_publication` проверяют своё ещё раньше — пробной карточкой).
#[test]
fn set_keys_refuses_a_patch_that_breaks_the_card_and_writes_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        assert!(ui_of(cx).cfg.validate().is_ok(), "в фикстуре карточка годна");
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = set_keys(cx, "Buh", &[("mode", "гибридный")]).unwrap_err();

        assert!(e.contains("не распознано, одна ли это машина"), "отказ называет величину словами человека: {e}");
        assert!(!e.contains("mode") && !e.contains("tunnel"), "ни ключа toml, ни его значений: {e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().mode, "tunnel", "и в памяти режим не сменился");
    });
}

/// **Сцена ЖИВОГО ПРОГОНА 22.11 — и решение владельца 23.11 по ней.** Владелец открыл окно, щёлкнул «Профиль» → «Разработчик» и
/// получил отказ. Карточка у него была такая: принимает подключения, база на другом компьютере, профиль «Бизнес-пользователь»,
/// папка пуста. Сперва (коммит `fcc4ab8`) отказ признали законным и починили его ПОКАЗ — слова в карточку, подсветку, курсор.
/// Владелец посмотрел и спросил: **«А зачем она отказалась, если я ещё в процессе настройки подключения?»**
///
/// Отказа здесь быть не должно вовсе: карточка настраивается, и незаполненные поля в ней — норма (окно открывается на пустом
/// файле параметров, чтобы человек его заполнил, — решение владельца 26.10). Этот тест держит ровно ту карточку и утверждает
/// новое правило целиком:
///
/// 1. **переключение ЗАПИСЫВАЕТСЯ** — и в памяти, и на диске;
/// 2. **слов отказа нет нигде** — ни возврата с ошибкой, ни строки в журнале;
/// 3. **папка от этого не перестала быть нужной** — её спрашивает ДЕЛО (`need::missing`), той единственной мерой, которой окно
///    подсвечивает поле и ставит в него курсор.
///
/// Третий пункт и есть граница: нехватка видна там, где человек просит сделать, а не там, где он только настраивает.
#[test]
fn the_owners_card_records_the_developer_profile_while_the_folder_is_empty() {
    in_app(|cx| {
        {
            let c = ui_of(cx).cfg.current_mut();
            c.role = "accept".into();
            c.base_here = false;
            c.mode = "tunnel".into();
            c.project = String::new();
        }
        with_params_file(ui_of(cx));
        assert_eq!(cfg::shown_fields(ui_of(cx).cfg.current()), &["project"], "базы у этой карточки нет — показанное поле одно");

        set_profile(cx, "Buh", "developer").expect("человек ещё настраивает подключение — отказывать нечему");

        // Пишется это в книгу рёбер, а не в настройки: профиль перестал быть ключом карточки (задача 4б-3).
        let state = ui_of(cx).kit.state().to_path_buf();
        let card = ui_of(cx).cfg.by_name("Buh").unwrap().id();
        assert_eq!(
            crate::access::granted_here(&state, &card).unwrap(),
            crate::access::Profile::Developer.abilities().unwrap(),
            "права выданы и прочитаны обратно с диска"
        );
        assert!(
            !journal_lines(cx).iter().any(|l| l.kind == Kind::Fail),
            "и ни слова отказа — ни человеку, ни в журнал: {:?}",
            journal_lines(cx)
        );
        // Папка нужна ДЕЛУ, и эта мера — та же, по которой окно подсвечивает поле и ставит в него курсор.
        assert_eq!(crate::need::missing(crate::need::Deed::Dump, ui_of(cx).cfg.current()), vec![crate::need::Field::Project]);
    });
}

/// Important 1 круга починки 1: все тесты `set_base_here` до этого круга
/// проверяли только `ui.cfg` и состав полей — ни один не смотрел на
/// записанный ТЕКСТ. Поставь вокруг `base_here` кавычки — эти тесты остались
/// бы зелёными, а файл стал бы негодным (`base_here` там не строка, и
/// следующая загрузка отвергла бы его целиком). Тест смотрит на оба конца:
/// и на написание (без кавычек), и — важнее — на то, что файл целиком
/// разбирается `toml::from_str`, потому что это держит смысл, а не только
/// внешний вид строки.
#[test]
fn set_base_here_writes_the_toml_bool_without_quotes_and_the_file_still_parses() {
    in_app(|cx| {
        with_params_file(ui_of(cx));

        set_base_here(cx, "Buh", false).unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        assert!(text.contains("base_here = false"), "булево пишется без кавычек:\n{text}");
        assert!(!text.contains("base_here = \"false\""), "и не строкой в кавычках:\n{text}");
        let back: Cfg = toml::from_str(&text).expect("файл после записи обязан разбираться целиком");
        assert!(!back.current().base_here, "и смысл тот же после перечитывания");
    });
}

/// Important 2 круга починки 1: `base_here` разбирается строго
/// (`str::parse::<bool>`), а не терпит произвольную строку. До починки
/// `value == "true"` читала любое чужое значение как `false` молча, унося на
/// диск неразбираемый токен (`base_here = yes`) и оставляя в памяти неверное
/// булево — диск и память расходились бы без единого слова отказа. Отказ —
/// до какой-либо записи, файл не тронут ни байтом.
#[test]
fn set_keys_refuses_an_unparsable_base_here_and_touches_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = set_keys(cx, "Buh", &[("base_here", "yes")]).unwrap_err();

        assert!(e.contains("base_here"), "отказ называет ключ: {e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
        assert!(ui_of(cx).cfg.by_name("Buh").unwrap().base_here, "и в памяти умолчание не тронуто");
    });
}

/// Задача 5 плана «Карточка публикации и удаление»: публикация стала полем
/// КАРТОЧКИ, а не одним переключателем на машину (решение владельца 1.11), и
/// пишется она у ИМЕНОВАННОГО соединения — не обязательно текущего.
///
/// Тест смотрит на ОБА конца записи — на текст файла и на `ui.cfg` (Review
/// Focus 4 задания): у `apply_parsed` есть немой catch-all `_ => {}`, и забудь
/// эта задача завести свой ключ там, запись легла бы в файл, а в памяти
/// публикация осталась бы прежней — карточка на экране не изменилась бы, зато
/// следующее «Сохранить» унесло бы в toml старую ось.
#[test]
fn set_publication_writes_one_key_of_a_foreign_card() {
    in_app(|cx| {
        let current = ui_of(cx).cfg.current().clone();
        ui_of(cx).cfg.connections.push(Connection {
            name: "Ромашка".into(),
            base_path: "C:\\Bases\\Romashka".into(),
            project: "C:\\proj\\Romashka".into(),
            // Адрес, вписанный человеком: он не догадка программы
            // (`cfg::derived_base_url` от этой папки — другая строка), и запись
            // публикации его не касается.
            base_url: "http://localhost:8081/Romashka/hs/mcp-1c".into(),
            ..current
        });
        with_params_file(ui_of(cx));

        set_publication(cx, "Ромашка", "webserver").unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        let back: Cfg = toml::from_str(&text).expect("файл после записи обязан разбираться целиком");
        assert_eq!(back.by_name("Ромашка").unwrap().publication, "webserver", "записано в свой блок:\n{text}");
        assert_eq!(back.by_name("Buh").unwrap().publication, "auto", "соседний блок не тронут:\n{text}");
        assert_eq!(
            back.by_name("Ромашка").unwrap().base_url,
            "http://localhost:8081/Romashka/hs/mcp-1c",
            "свой адрес человека остался на месте:\n{text}"
        );
        assert_eq!(ui_of(cx).cfg.by_name("Ромашка").unwrap().publication, "webserver", "и в памяти то же, что в тексте");
    });
}

/// Выведенный от каталога базы адрес в toml написали МЫ (`carried_base_url` в
/// обычном режиме), а не человек, — и в режиме «публикует платформа 1С»
/// принять его за ответ нельзя: проба по нашей догадке ушла бы на чужой
/// веб-сервер. Карточка такой адрес и показывает пустым полем
/// (`panel::shown_base_url`), значит и в файле его быть не должно. Тот же
/// довод уже записан у `tray::apply_publication` — здесь он для точечной
/// записи чужой карточки.
#[test]
fn switching_a_card_to_webserver_drops_the_address_we_derived_ourselves() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().base_path = "C:\\Bases\\Buh".into();
        ui_of(cx).cfg.current_mut().base_url = cfg::derived_base_url("C:\\Bases\\Buh");
        with_params_file(ui_of(cx));

        set_publication(cx, "Buh", "webserver").unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        let back: Cfg = toml::from_str(&text).expect("файл после записи обязан разбираться целиком");
        assert_eq!(back.current().publication, "webserver", "{text}");
        assert_eq!(back.current().base_url, "", "нашу догадку сняли:\n{text}");
        assert_eq!(ui_of(cx).cfg.current().base_url, "", "и в памяти то же, что в тексте");
    });
}

/// Обратная сторона того же правила: адрес, который вписал человек, — ответ, и
/// его не трогает никто. Сравнение строк живёт ровно в одном месте
/// (`cfg::is_derived_address`), и этот тест стоит за тем, чтобы «уборка»
/// однажды не стала безусловной: у человека, чья база и правда опубликована
/// как `http://localhost/<папка>`, она стёрла бы настоящий адрес.
#[test]
fn switching_a_card_to_webserver_keeps_an_address_the_person_typed() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().base_path = "C:\\Bases\\Buh".into();
        ui_of(cx).cfg.current_mut().base_url = "http://localhost:8081/Buh/hs/mcp-1c".into();
        with_params_file(ui_of(cx));

        set_publication(cx, "Buh", "webserver").unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        let back: Cfg = toml::from_str(&text).expect("файл после записи обязан разбираться целиком");
        assert_eq!(back.current().base_url, "http://localhost:8081/Buh/hs/mcp-1c", "{text}");
        assert_eq!(ui_of(cx).cfg.current().base_url, "http://localhost:8081/Buh/hs/mcp-1c");
    });
}

/// Important 1 круга починки 1 задачи 5: когда `save_host` отказал (с 23.11
/// это негодное значение или парный запрет, а не пустое поле — довод у
/// `cfg::Connection::validate`), в файл всё равно ложится намерение человека — и
/// при уходе в «публикует платформа 1С» это ПАРА ключей, а не один. До правки
/// писался только `publication`, а выведенный нами адрес снимался лишь в
/// памяти: на диске оставалась догадка, замок про неё молчал (поле непустое), и
/// проба уходила на чужой веб-сервер на 80, а окно при следующем показе
/// возвращало догадку и в память.
///
/// Тест смотрит на оба конца, и на ОДНУ запись: оба ключа в одном тексте.
#[test]
fn the_tray_writer_puts_a_pair_of_keys_in_one_pass() {
    in_app(|cx| {
        ui_of(cx).cfg.current_mut().base_path = "C:\\Bases\\Buh".into();
        ui_of(cx).cfg.current_mut().base_url = cfg::derived_base_url("C:\\Bases\\Buh");
        with_params_file(ui_of(cx));

        save_tray_keys(ui_of(cx), &[("publication", "webserver"), ("base_url", "")]).unwrap();

        let text = std::fs::read_to_string(ui_of(cx).kit.state_path(cfg::FILE)).unwrap();
        let back: Cfg = toml::from_str(&text).expect("файл после записи обязан разбираться целиком");
        assert_eq!(back.current().publication, "webserver", "{text}");
        assert_eq!(back.current().base_url, "", "нашей догадки в файле не осталось:\n{text}");
        // Именно строкой ключа: сам адрес-догадка упоминается ещё и в объяснениях
        // образца, и поиск по подстроке без ключа ловил бы комментарий.
        assert!(!text.contains("base_url = \"http://localhost/Buh/hs/mcp-1c\""), "и ни одной строкой ключа:\n{text}");
        assert_eq!(ui_of(cx).cfg.current().base_url, "", "и в памяти то же, что в тексте");
        assert_eq!(ui_of(cx).cfg.current().publication, "webserver");
    });
}

/// Minor 3 круга починки 1 задачи 5: писатель публичный, и проверка значения —
/// рубеж доверия, а не украшение (с нынешних вызывающих она недостижима: слова
/// идут из словаря `'static`). Отказ — ДО какой-либо записи, тем же приёмом,
/// каким закрыт отказ `set_keys` на неразбираемом `base_here`: файл не тронут
/// ни байтом.
#[test]
fn set_publication_refuses_an_unknown_value_and_touches_nothing() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        let e = set_publication(cx, "Buh", "iis").unwrap_err();

        assert!(e.contains("кто публикует базу"), "отказ называет поле словами человека: {e}");
        assert!(!e.contains("publication") && !e.contains("auto") && !e.contains("webserver"), "без ключа toml и без его значений: {e}");
        assert!(e.contains("выберите"), "и говорит, что сделать: {e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "отказ не пишет");
        assert_eq!(ui_of(cx).cfg.by_name("Buh").unwrap().publication, "auto", "и в памяти прежнее значение не тронуто");
    });
}

/// Minor 1 круга починки 1: пустой список ключей — не правка, а её
/// отсутствие, и функция даже не обязана искать карточку по имени — для
/// пустой правки оно ей не нужно. Лучшее доказательство — ИМЯ, которого в
/// списке нет: до починки `set_keys` сначала читала бы файл и искала бы
/// карточку (`connection_named`), отказывая про опечатку в имени, хотя для
/// пустой правки и имя, и файл не при чём. Проверка на байт файла здесь
/// лишь подтверждает, что отказа не произошло молча вместо успеха — главное
/// в `.unwrap()` на неизвестном имени.
#[test]
fn set_keys_with_no_keys_touches_nothing_not_even_for_an_unknown_name() {
    in_app(|cx| {
        with_params_file(ui_of(cx));
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        let before = std::fs::read_to_string(&path).unwrap();

        set_keys(cx, "Чего-то такого нет", &[]).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "пустой список — файл не тронут");
    });
}

// Задача 6 плана «Канал и зачисление»: диалог разрешения.

fn a_request() -> crate::enroll::Request {
    crate::enroll::Request { who: crate::enroll::Who::Peer(a_request_peer()), about: a_card_about() }
}

/// Ключ УЗЛА той стороны, которой пришла заявка фикстуры: книга допуска и тикет ключуются им, а не просителем вообще
/// (`enroll::Who` — у местного клиента узла нет вовсе, и в этих тестах его не бывает).
fn a_request_peer() -> iroh::EndpointId {
    iroh::SecretKey::from_bytes(&[42u8; 32]).public()
}

/// О чём заявка фикстуры: карточка «Ромашка», её ключ и её база. Случай
/// отдельно от самой заявки — чтобы тесты, которым нужно подменить одно поле,
/// собирали его целиком, а не мимо типа.
fn a_card_about() -> crate::enroll::About {
    crate::enroll::About::Card {
        card_name: "Ромашка".into(),
        // Ключ карточки у заявки — НАШ: отвечает на неё наша книга допуска.
        card: "ИДЕНТИФИКАТОР-БАЗЫ-7731".into(),
        base: crate::wire::BaseFields {
            // Поле, которое по каналу приехало и в диалог НЕ попадёт: оно
            // её слово, но выглядит как факт.
            base_id: "ИДЕНТИФИКАТОР-БАЗЫ-7731".into(),
            base_name: "Бухгалтерия Ромашки".into(),
            write: true,
        },
        says_name: "Заказчик Ромашка".into(),
    }
}

/// Ключ карточки, к которой идёт заявка фикстуры. У заявки к карточке он есть
/// всегда, и `expect` здесь не декорация: не бывает его только у заявки гостя
/// (`enroll::About::Guest`), а эти тесты про карточку.
fn a_card_key() -> crate::cfg::CardId {
    a_request().card().cloned().expect("заявка фикстуры — к карточке")
}

/// Заявка, которой уже некому отвечать — тем же приёмом, которым разговор
/// роняет её в живом коде (вышел срок, сорвалась связь): приёмник уронен
/// раньше, чем кто-нибудь успел позвать `answer`. Поле канала у `Pending`
/// приватно (задача 2 плана «Пара переезжает в бек»), и после переезда
/// собрать такую заявку литералом структуры, как раньше, уже нельзя.
fn gone_pending(request: crate::enroll::Request) -> crate::gui::Pending {
    let (tx, _rx) = tokio::sync::oneshot::channel();
    crate::gui::Pending::new(request, tx)
}

/// Закрытый без ответа диалог — НЕ разрешение и НЕ отказ: заявка остаётся в
/// списке ровно как была, слово «ждёт разрешения» на месте. Отказ её снимает
/// и оставляет ИСХОД; разрешение снимает и исход стирает.
///
/// Падал так: `answer_request` не существовало, а `Ui` не держал ни заявок,
/// ни отказов — закрыть диалог было негде и нечему.
#[test]
fn closing_the_dialog_without_an_answer_leaves_the_request_hanging() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let card = a_card_key();
        crate::gui::enrollment(cx).waiting.take(gone_pending(a_request()));

        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::NoAnswer);
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 1, "закрытие без ответа заявку не снимает");
        assert!(!crate::gui::enrollment(cx).waiting.lock()[0].answered(), "и ответом не считается");
        assert!(crate::gui::enrollment(cx).declined.is_empty(), "и отказом не притворяется");
        // Стережётся СМЫСЛ, а не буква: человеку сказано, что просьба не пропала
        // и ответить ещё можно. Прежде тест держал дословное «ждёт ответа» — и
        // держал бы его вечно, хотя сама формулировка была нашей заметкой себе
        // («её строка первая в списке» — правило нашей же вёрстки).
        let lines = journal_lines(cx);
        let said = &lines.last().unwrap().line.text;
        assert!(said.contains("Ромашка"), "названа карточка: {said}");
        assert!(said.contains("никуда не делась") && said.contains("ответить"), "сказано, что просьба жива: {said}");

        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Deny);
        // «Ответили» вместо «сняли со списка»: со списка заявку снимает уборка
        // (`enroll::Requests` — там довод, зачем отвеченная лежит до неё), а с
        // экрана она пропадает в ту же секунду — ждать её больше нечего.
        assert!(crate::gui::enrollment(cx).waiting.lock()[0].answered(), "отказ — это ответ: ждать эту заявку больше нечего");
        assert!(!crate::gui::enrollment(cx).waiting.lock()[0].reachable(), "и на экране её больше нет");
        assert_eq!(crate::gui::enrollment(cx).declined, vec![card.clone()], "а исход остаётся: слово «отклонено» на строке");

        // Разрешение по новой заявке стирает прошлый исход: карточка больше не
        // «отклонено».
        crate::gui::enrollment(cx).waiting.take(gone_pending(a_request()));
        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Allow);
        assert!(crate::gui::enrollment(cx).waiting.lock()[0].answered(), "разрешение — тоже ответ");
        assert!(crate::gui::enrollment(cx).declined.is_empty(), "разрешённая карточка не носит прошлый отказ");
    });
}

/// Решение человека уезжает туда, где его ждёт разговор зачисления
/// (`enroll::accept_side` висит на `decide`). Без этого «Разрешить» было бы
/// словом в журнале и ничем больше.
#[test]
fn the_answer_travels_back_to_the_conversation() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        crate::gui::enrollment(cx).waiting.take(crate::gui::Pending::new(a_request(), tx));
        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Allow);
        assert_eq!(rx.try_recv().unwrap(), Decision::Allow);

        // Ответить некуда — молчать нельзя: человек нажал «Разрешить» и иначе
        // ждал бы подключения, которого не будет.
        crate::gui::enrollment(cx).waiting.take(gone_pending(a_request()));
        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Allow);
        assert!(journal_lines(cx).last().unwrap().line.text.contains("не удалось"), "{:?}", journal_lines(cx).last());
    });
}

/// Повтор ТОГО ЖЕ ключа заменяет свою прежнюю заявку: отпечаток на экране у
/// них один, и две записи об одном и том же человеку нечем различить.
/// Прошлый отказ по карточке новая заявка перебивает — иначе позванный
/// второй раз читал бы свой прежний отказ вместо приглашения ответить.
#[test]
fn a_repeat_from_the_same_key_replaces_its_own_request_and_the_refusal() {
    in_app(|cx| {
        crate::gui::enroll_of(cx, |e| e.declined.push(a_card_key()));
        take_request(cx, gone_pending(a_request()));
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 1);
        assert!(crate::gui::enrollment(cx).declined.is_empty(), "новая заявка перебивает прошлый исход");

        take_request(cx, gone_pending(a_request()));
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 1, "тот же ключ — та же заявка, а не вторая запись о ней");

        // Заявка по другой карточке соседку не трогает: отзыв и разрешение
        // адресуются карточкой, и путать их нельзя.
        // Адресуется заявка НАШИМ ключом (`Request::card`): проводный вид рядом — это то, что показывают человеку.
        let about = crate::enroll::About::Card {
            card_name: "Клевер".into(),
            card: "ДРУГОЙ-КЛЮЧ".into(),
            base: crate::wire::BaseFields {
                base_id: "ДРУГОЙ-КЛЮЧ".into(), base_name: "Бухгалтерия Клевера".into(), write: true
            },
            says_name: "Заказчик Клевер".into(),
        };
        let other = crate::enroll::Request { about, ..a_request() };
        take_request(cx, gone_pending(other));
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 2);
    });
}

/// HIGH 1 проверки безопасности, дословно: «ответ человека применяется не к
/// той заявке, которую ему показали». Последовательность из находки:
/// человеку показан диалог с отпечатком стороны А, он снимает трубку сверить
/// его голосом — в эти секунды приходит заявка стороны Б на ту же карточку —
/// человек жмёт «Разрешить». Разрешение обязано уйти А и только А: Б он не
/// видел и не сверял, а на конце этого решения доступ к базе.
///
/// Падал так: `take_request` вытеснял прежнюю заявку по одному имени
/// карточки, а `answer_request` искал её тоже по имени — ответ про А
/// доставался Б, и весь смысл диалога (решение 7 спеки: человек смотрит на
/// отпечаток) обнулялся.
#[test]
fn the_answer_goes_to_the_request_the_person_was_shown_and_to_no_other() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let (a_tx, mut a_rx) = tokio::sync::oneshot::channel();
        let (b_tx, mut b_rx) = tokio::sync::oneshot::channel();
        let a = a_request();
        let b = crate::enroll::Request { who: crate::enroll::Who::Peer(iroh::SecretKey::from_bytes(&[77u8; 32]).public()), ..a_request() };
        assert_ne!(a.who, b.who, "иначе тест проверяет не то");

        // Диалог открыт по А — ключ той стороны запомнен ДО показа.
        take_request(cx, crate::gui::Pending::new(a.clone(), a_tx));
        let shown = a.who.clone();
        // Пока человек сверяет отпечаток по телефону, встаёт в очередь Б.
        take_request(cx, crate::gui::Pending::new(b.clone(), b_tx));
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 2, "чужая заявка показанную не вытесняет");

        answer_request(cx, a.card_name(), &shown, Decision::Allow);
        assert_eq!(a_rx.try_recv().unwrap(), Decision::Allow, "разрешение обязано уйти той стороне, чей отпечаток сверяли");
        // Б ничего не получила: канал жив, но пуст — `try_recv` отвечает `Empty`,
        // а не `Ok` с пустым значением (`tokio::sync::oneshot`, в отличие от
        // `futures::channel::oneshot`, не оборачивает ответ в `Option`).
        assert!(
            matches!(b_rx.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)),
            "сторона, которую человек не видел, разрешения не получает"
        );
        // Б осталась ждать своей очереди — её человек увидит своим диалогом. Считаются ЖДУЩИЕ, а не все записи списка: отвеченная А
        // лежит там до уборки нарочно (`enroll::Requests`), но ждать её больше нечего и на экране её нет.
        let held = crate::gui::enrollment(cx).waiting.lock();
        let still: Vec<&crate::gui::Pending> = held.iter().filter(|p| p.reachable()).collect();
        assert_eq!(still.len(), 1);
        assert_eq!(still[0].request.who, b.who);
    });
}

/// **Critical, ревью круга 1 задачи 2 плана «Окно в okta-ui»: ответ на
/// ПЕРВУЮ заявку очереди обязан пустить часы ВТОРОЙ, а не оставить её без
/// них.**
///
/// `answer_request` зовёт `note_question_on_screen` изнутри СВОЕГО же
/// обновления сущности — та же дорога, которой человек щёлкает «Разрешить»
/// по первому вопросу очереди из двух (докстрока `answer_request` сама
/// зовёт очередь обычным делом). Прежде `note_question_on_screen` спрашивала
/// видимость окна зовом `AnyWindowHandle::update` — а тот возвращает `Err`,
/// будучи позван РЕЕНТЕРАНТНО (окно уже вынуто из слота на время внешнего
/// обновления, `gpui-pre/src/app.rs`), и `unwrap_or(false)` превращал
/// законный отказ в «не видно»: вторая заявка вставала бы БЕЗ часов, и
/// секунда без ответов становилась бы секундой-двумя, зависящими от такта, —
/// ровно тот дефект, который чинила задача 5 прошлой ветки.
///
/// Проба не открывает настоящего окна (в прогоне его и не бывает): видимость
/// выставляется сущности напрямую, тем же полем (`window_visible`), что пишет
/// наблюдатель платформы в живом окне.
#[test]
fn answering_the_first_request_in_a_queue_arms_the_second() {
    in_app(|cx| {
        use crate::enroll::Decision;
        crate::gui::enroll_of(cx, |e| e.window_visible = true);

        let (a_tx, _a_rx) = tokio::sync::oneshot::channel();
        let (b_tx, _b_rx) = tokio::sync::oneshot::channel();
        let a = a_request();
        let b = crate::enroll::Request { who: crate::enroll::Who::Peer(iroh::SecretKey::from_bytes(&[77u8; 32]).public()), ..a_request() };
        assert_ne!(a.who, b.who, "иначе проба проверяет не то");

        take_request(cx, crate::gui::Pending::new(a.clone(), a_tx));
        take_request(cx, crate::gui::Pending::new(b.clone(), b_tx));

        let shown = a.who.clone();
        answer_request(cx, a.card_name(), &shown, Decision::Allow);

        // Теперь на экране Б, и у неё обязаны быть часы: окно видно, а
        // `note_question_on_screen` внутри `answer_request` обязана была
        // это увидеть, а не получить ложное «не видно» от сломанного
        // реентерантного зова платформы.
        let now = std::time::Instant::now();
        assert!(
            crate::gui::enrollment(cx).answers_armed(&b, now + crate::gui::ask::ARM),
            "вторая заявка очереди осталась без часов — секунда снова зависит от такта, а не от появления вопроса"
        );
    });
}

/// Та же защита с другого конца: показанной заявки уже нет (разговор
/// кончился), а по той же карточке стоит ЧУЖАЯ. Ответ не достаётся ей и не
/// решает вообще ничего — ни разрешения, ни отказа, ни записи «отклонено».
#[test]
fn an_answer_to_a_gone_request_touches_no_one_else() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let (b_tx, mut b_rx) = tokio::sync::oneshot::channel();
        let gone = a_request().who;
        let b = crate::enroll::Request { who: crate::enroll::Who::Peer(iroh::SecretKey::from_bytes(&[77u8; 32]).public()), ..a_request() };
        take_request(cx, crate::gui::Pending::new(b.clone(), b_tx));

        answer_request(cx, b.card_name(), &gone, Decision::Deny);
        // Канал жив, но пуст — тем же приёмом, что выше: `Empty`, а не `Ok(None)`.
        assert!(matches!(b_rx.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)), "отказ чужой заявке не адресуется");
        assert_eq!(crate::gui::enrollment(cx).waiting.lock().len(), 1, "чужая заявка со списка не снимается");
        assert!(crate::gui::enrollment(cx).waiting.lock()[0].reachable(), "и ждать её не перестала");
        assert!(crate::gui::enrollment(cx).declined.is_empty(), "исхода, которого человек не выбирал про ЭТУ сторону, карточка не носит");
        // Смысл, а не буква: человеку сказано, что ТОЙ просьбы уже нет и что
        // делать дальше. Прежняя формулировка объясняла ему наше устройство
        // («отпечаток был у другой стороны») — такую строку вслух не произнесут.
        let lines = journal_lines(cx);
        let said = &lines.last().unwrap().line.text;
        assert!(said.contains("больше нет") && said.contains("«Разрешить»"), "сказано, что просьбы нет и что делать: {said}");
    });
}

/// Important 3 ревью задач 6 и 7: книга в окне — снимок с момента СВОЕГО
/// чтения (`Book::of` отдаёт его, а не диск), а зачисление пишет её другой
/// `Book` — тот, что держит разговор, в своём потоке. Без перечтения карточка
/// сразу после «Разрешить» говорила бы «Вы ещё никому не разрешили подключаться» и показывала
/// ноль — до перезапуска окна или до собственной его записи.
///
/// Падал так: `reread_book` не существовало, `ui.book` заводился один раз в
/// `launch` и больше не менялся.
#[test]
fn the_book_is_reread_after_the_person_allows() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let state = ui_of(cx).kit.state().to_path_buf();
        crate::gui::enroll_of(cx, |e| e.book = Some(crate::enrolled::Book::open(&state).unwrap()));
        let card = a_card_key();
        assert_eq!(crate::gui::enrollment(cx).book.as_ref().unwrap().of(&card).len(), 0, "иначе тест проверяет не то");

        // Так это и происходит на деле: зачисление пишет ДРУГОЙ `Book` на тот же
        // файл, пока окно держит свой снимок.
        let peer = a_request_peer();
        let mut conversation = crate::enrolled::Book::open(&state).unwrap();
        conversation.enroll(&card, peer, "Заказчик", true, crate::wire::Side::WithAgents, None).unwrap();
        assert_eq!(
            crate::gui::enrollment(cx).book.as_ref().unwrap().of(&card).len(),
            0,
            "снимок окна о чужой записи сам не узнаёт — это и была находка"
        );

        let (tx, mut rx) = tokio::sync::oneshot::channel();
        crate::gui::enrollment(cx).waiting.take(crate::gui::Pending::new(a_request(), tx));
        answer_request(cx, Some("Ромашка"), &crate::enroll::Who::Peer(peer), Decision::Allow);
        assert_eq!(rx.try_recv().unwrap(), Decision::Allow, "решение обязано уехать — иначе перечтения и не будет");

        let parties = crate::gui::enrollment(cx).book.as_ref().unwrap().of(&card);
        assert_eq!(parties.len(), 1, "карточка сразу после «Разрешить» обязана показать зачисленную сторону");
        assert_eq!(parties[0].key, peer);
    });
}

/// Та же беда у второй двери: новая заявка значит, что по каналу что-то
/// произошло, — книгу мог переписать разговор (зачисление соседней карточки,
/// отзыв из второго процесса).
#[test]
fn the_book_is_reread_when_a_request_arrives() {
    in_app(|cx| {
        let state = ui_of(cx).kit.state().to_path_buf();
        crate::gui::enroll_of(cx, |e| e.book = Some(crate::enrolled::Book::open(&state).unwrap()));
        let peer = a_request_peer();
        crate::enrolled::Book::open(&state)
            .unwrap()
            .enroll(&"Клевер".into(), peer, "Сосед", false, crate::wire::Side::WithAgents, None)
            .unwrap();
        assert_eq!(crate::gui::enrollment(cx).book.as_ref().unwrap().of(&"Клевер".into()).len(), 0, "иначе тест проверяет не то");

        take_request(cx, gone_pending(a_request()));
        assert_eq!(
            crate::gui::enrollment(cx).book.as_ref().unwrap().of(&"Клевер".into()).len(),
            1,
            "книга обязана быть перечитана на событии о заявке"
        );
    });
}

/// Разрешение гасит код (`accept_side` зовёт `access::redeem`, шаг пятый
/// спеки), и строка, которую человек передавал, с этой секунды никого не
/// впустит. Держать её в карточке значило бы предлагать передать погашенный
/// код — тот случай, которого срок тикета не ловит: по сроку он ещё жив.
#[test]
fn allowing_drops_the_code_it_spent() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let card = a_card_key();
        let ticket = crate::ticket::Ticket::issue(a_request_peer(), None, Vec::new()).unwrap();
        crate::gui::enrollment(cx).codes.lock().push((card.clone(), ticket));
        let (tx, _rx) = tokio::sync::oneshot::channel();
        crate::gui::enrollment(cx).waiting.take(crate::gui::Pending::new(a_request(), tx));

        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Allow);
        assert!(crate::gui::enrollment(cx).codes.lock().is_empty(), "погашенный зачислением код в карточке не остаётся");
    });
}

/// Находка 3 задачи 2 плана починки по двум ревью: гасит код РАЗРЕШЕНИЕ,
/// которое дошло, — а не нажатие кнопки.
///
/// Падало так: `answer_request` чистила строку выданного кода ДО того, как
/// узнавала, доехал ли ответ. `access::redeem` зовёт не окно, а разговор, получив
/// этот самый ответ: разговор кончился — тикет в книге жив ещё сутки, человеку
/// сказано словами, что там уже не ждут ответа, а строки кода, который у
/// него всё ещё работает, в карточке больше нет. Вернуть её оттуда нечем,
/// кроме «Выдать новый» — то есть погасив годный код.
#[test]
fn an_allowance_that_never_arrived_keeps_the_code_it_did_not_spend() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let card = a_card_key();
        let ticket = crate::ticket::Ticket::issue(a_request_peer(), None, Vec::new()).unwrap();
        crate::gui::enrollment(cx).codes.lock().push((card.clone(), ticket));
        // Разговор кончился: отвечать некуда — ровно то, о чём окно и говорит
        // словами «там уже не ждут ответа».
        crate::gui::enrollment(cx).waiting.take(gone_pending(a_request()));

        answer_request(cx, Some("Ромашка"), &a_request().who, Decision::Allow);

        assert!(
            journal_lines(cx).last().unwrap().line.text.contains("не удалось"),
            "фикстура: ответ и правда не доехал — {:?}",
            journal_lines(cx).last()
        );
        assert_eq!(crate::gui::enrollment(cx).codes.lock().len(), 1, "никто не гасил этот код — он обязан остаться у человека на руках");
    });
}

/// Заявка МЕСТНОГО агентского клиента к той же карточке: узла у него нет вовсе,
/// личность — отпечаток предъявленного ключа (`enroll::Who::LocalKey`), а кода
/// подключения он не вставлял — он пришёл по адресу.
fn a_local_client_request() -> crate::enroll::Request {
    crate::enroll::Request {
        who: crate::enroll::Who::LocalKey(crate::enrolled::fingerprint("ключ местного клиента".as_bytes())),
        about: crate::enroll::About::LocalAgent {
            card: "ИДЕНТИФИКАТОР-БАЗЫ-7731".into(),
            card_name: "Ромашка".into(),
            says_name: "Клиент владельца".into(),
        },
    }
}

/// **Ответ местному агентскому клиенту не трогает ни код карточки, ни её исход**
/// (находка 1 ревью задачи 2 плана локального одобрения).
///
/// Сценарий живой и стоит дорого: человек выдал код подключения партнёру, а
/// постучался местный клиент — тот пришёл по адресу со своим ключом и к коду
/// партнёра отношения не имеет. Прежде оба правила спрашивали «есть ли у заявки
/// карточка» (`Request::card`), а у местного клиента она есть. «Разрешить»
/// гасило бы код партнёра — вернуть его оттуда нечем, кроме как погасив годный,
/// — и партнёр подключиться уже не мог; «Отклонить» ставило бы строке карточки
/// исход «отклонено» про подключение, которого не было. Ответчик на «была ли
/// тут партнёрская заявка по коду» теперь один (`Request::code_card`).
#[test]
fn answering_a_local_client_leaves_the_partner_code_and_the_card_outcome_alone() {
    in_app(|cx| {
        use crate::enroll::Decision;
        let card = a_card_key();
        let ticket = crate::ticket::Ticket::issue(a_request_peer(), None, Vec::new()).unwrap();
        crate::gui::enrollment(cx).codes.lock().push((card.clone(), ticket));
        let local = a_local_client_request();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        crate::gui::enrollment(cx).waiting.take(crate::gui::Pending::new(local.clone(), tx));

        answer_request(cx, Some("Ромашка"), &local.who, Decision::Allow);
        assert_eq!(rx.try_recv().unwrap(), Decision::Allow, "фикстура: ответ и правда дошёл — иначе тест стережёт не то");
        assert_eq!(
            crate::gui::enrollment(cx).codes.lock().len(),
            1,
            "код выдан партнёру и не востребован: местному клиенту гасить его нечем"
        );

        // Отказ местному — тоже не исход карточки: слово «отклонено» на её строке
        // говорит о партнёрском подключении.
        let (tx, _rx) = tokio::sync::oneshot::channel();
        crate::gui::enrollment(cx).waiting.take(crate::gui::Pending::new(local.clone(), tx));
        answer_request(cx, Some("Ромашка"), &local.who, Decision::Deny);
        assert!(
            crate::gui::enrollment(cx).declined.is_empty(),
            "отклонённый местный клиент не ставит карточке исхода: {:?}",
            crate::gui::enrollment(cx).declined
        );

        // И приход его заявки прошлого отказа ПАРТНЁРУ не отменяет — тот же вопрос
        // и тот же ответчик.
        crate::gui::enroll_of(cx, |e| e.declined.push(card.clone()));
        take_request(cx, gone_pending(a_local_client_request()));
        assert_eq!(crate::gui::enrollment(cx).declined, vec![card], "отказ партнёру на строке остаётся: местный клиент не про него");
    });
}

/// Разрешения, у которых не осталось карточки, обязаны быть НАЗВАНЫ.
///
/// Книга ключуется ключом карточки, а ключ человек может у карточки отнять:
/// строка `id` живёт в файле настроек, который весь написан для правки
/// руками. Удалил строку — ключ выведется из нынешнего имени, карточка станет
/// другой, и выданные ею разрешения осиротеют. До этой проверки программа о
/// таком молчала: карточка писала «Вы ещё никому не разрешили подключаться»,
/// книга держала записи, а отозвать их было нечем — человек терял выданный им
/// самим доступ и не узнавал об этом (находка второго ревью всей ветки).
///
/// Второе утверждение не мельче первого: книга перечитывается после КАЖДОГО
/// события, которое могло её переменить, и строка без памяти легла бы в
/// журнал десятки раз за вечер.
#[test]
fn enrolments_without_a_card_are_said_out_loud_once() {
    in_app(|cx| {
        let state = ui_of(cx).kit.state().to_path_buf();
        // Ключ, которого среди карточек нет вовсе: так выглядит книга после того,
        // как у карточки отняли её строку `id`.
        crate::enrolled::Book::open(&state)
            .unwrap()
            .enroll(&"ключ-сироты".into(), a_request_peer(), "Заказчик", false, crate::wire::Side::WithAgents, None)
            .unwrap();

        crate::gui::save::reread_book(cx);
        let said = journal_lines(cx).iter().filter(|l| l.text.contains("не нашлось соединения")).count();
        assert_eq!(said, 1, "о сиротах сказано словами: {:?}", journal_lines(cx).iter().map(|l| &l.text).collect::<Vec<_>>());

        crate::gui::save::reread_book(cx);
        crate::gui::save::reread_book(cx);
        let again = journal_lines(cx).iter().filter(|l| l.text.contains("не нашлось соединения")).count();
        assert_eq!(again, 1, "сказано ОДИН раз, а не на каждом перечтении");
    });
}

/// **Поля НЕтекущей карточки доезжают до файла, и доезжают в ЕЁ блок** — повод владельца 10.11: «Поля правятся у текущего чего-то? Мы
/// походу никогда тут не уйдем от абсурда». До этой правки единственный писатель полей заменял `Cfg::current()`, и запись нетекущей
/// карточки уехала бы в чужой блок toml — ради этого поля на экране гасили и объясняли человеку словами, почему они погашены.
///
/// Доказательство адресное, а не «в файле где-то появилось новое значение»: такое утверждение прошло бы и в том случае, когда правка легла
/// в блок текущей карточки — ровно тот промах, против которого тест и писан. Поэтому проверяются ОБА блока и корневой `current`: правка в
/// своём, чужой не тронут, а корневой ключ от правки полей не переезжает (его меняет только подключение агентов).
#[test]
fn fields_of_a_card_that_is_not_the_current_one_reach_its_own_block() {
    in_app(|cx| {
        let store = crate::secrets::Store::file(ui_of(cx).kit.state());
        ui_of(cx).cfg = cfg::cfg_with(&["Buh", "Ромашка"]);
        let path = ui_of(cx).kit.state_path(cfg::FILE);
        std::fs::write(&path, ui_of(cx).cfg.render(&store).unwrap()).unwrap();
        assert_eq!(ui_of(cx).cfg.current().name, "Buh", "фикстура: правим НЕ текущую карточку");

        let mut host = ui_of(cx).cfg.connections[1].clone();
        host.db_user = "Кассир".into();
        save_host(cx, host).unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 1, "db_user").as_deref(),
            Some("Кассир"),
            "правка легла в блок правленой карточки:\n{after}"
        );
        assert_eq!(
            common::toml_render::get_in(&after, cfg::CONNECTION, 0, "db_user").as_deref(),
            Some("Администратор"),
            "и не уехала в блок текущей:\n{after}"
        );
        assert_eq!(ui_of(cx).cfg.by_name("Ромашка").unwrap().db_user, "Кассир", "в памяти окна — то же, что на диске");
        assert_eq!(ui_of(cx).cfg.current().name, "Buh", "правка полей текущее соединение не переключает");
    });
}

/// **Отзыв, сделанный ЧУЖИМ процессом, пропадает из окна за один такт — и не позже** (круг правок 2 задачи 9).
///
/// Беда, которую мера держит: `Book` окна — снимок с момента своего последнего чтения, а набранный `1c-connect revoke` пишет свою
/// `Book` на тот же файл. Перечитывала книгу только `reread_book`, и только по событиям; не случись на машине ничего, окно
/// показывало бы снятую сторону БЕЗ СРОКА. Человек, видящий её в списке, считает её зачисленной и отзыв не повторит.
///
/// Половины две, и обе нужны. Первая — что такт правда забирает чужую правку (до него снимок нарочно проверяется устаревшим: не
/// будь он устаревшим, мера сторожила бы пустое место). Вторая — что такт эту строку ЗОВЁТ: убери её из `tick`, и первая половина
/// осталась бы зелёной, сторожа функцию, которую никто не вызывает. Сторож текстовый по той же причине, что у
/// `main::tests::the_window_branch_hands_the_whole_start_to_one_path`: `tick` принимает живой `App` GPUI, которого в прогоне нет.
#[test]
fn a_revoke_by_another_process_leaves_the_window_within_one_tick() {
    in_app(|cx| {
        ui_of(cx).cfg = cfg::cfg_with(&["Ромашка"]);
        let card = ui_of(cx).cfg.current().id();
        let key = iroh::SecretKey::from_bytes(&[11u8; 32]).public();
        let mut book = crate::enrolled::Book::open(ui_of(cx).kit.state()).expect("книга допуска завелась");
        book.enroll(&card, key, "Заказчик", true, crate::wire::Side::WithAgents, None).expect("зачисление записалось");
        crate::gui::enroll_of(cx, |e| e.book = Some(book));

        // Чужой процесс — своя `Book` на тот же файл, ровно как набранный `1c-connect revoke`.
        crate::enrolled::Book::open(ui_of(cx).kit.state()).expect("книга допуска").revoke(&card, key).expect("отзыв записался");
        assert_eq!(
            crate::gui::enrollment(cx).book.as_ref().expect("книга у окна").of(&card).len(),
            1,
            "снимок окна устарел — иначе мере нечего ловить"
        );

        super::refresh_book_on_tick(cx, std::time::SystemTime::now());
        assert!(
            crate::gui::enrollment(cx).book.as_ref().expect("книга у окна").of(&card).is_empty(),
            "за один такт окно обязано узнать об отзыве"
        );
        assert!(journal_lines(cx).is_empty(), "удавшийся такт молчит: журнал носит строки человеку, а не отчёт о своём здоровье");

        const SRC: &str = include_str!("../mod.rs");
        let from = SRC.find("fn tick(cx: &mut App)").expect("тик на месте");
        let rest = &SRC[from..];
        // Ровно тело тика, а не «сколько-то знаков от его начала»: отмеренный кусок однажды перестал бы доставать до нужной строки от
        // одной дописанной сверху, и сторож позеленел бы молча. Конец тела — начало следующей функции в файле.
        let body = &rest[..rest.find("\nfn ").unwrap_or(rest.len())];
        // Строки комментариев выброшены, и это не придирка: закомментированный вызов сторож прошёл бы, а имя функции стоит ещё и в
        // прозе над ним (проба краснотой: закомментируй вызов — без этой чистки тест остаётся зелёным).
        let code: String = body.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        assert!(code.contains("refresh_book_on_tick(cx, wall)"), "тик обязан звать перечитывание: без этого устарелость снова без срока");
        // И стенные часы у тика ОДНИ на всё, что ниже решает о сроке: два зова `SystemTime::now()` в одном тике — две меры на вопрос
        // «который час» (находка 4 повторного ревью задачи 1).
        assert_eq!(code.matches("SystemTime::now()").count(), 1, "стенные часы тик спрашивает один раз:\n{code}");
    });
}
