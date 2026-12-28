//! Значок в трее, его меню (включая подменю «Тема») и мост событий ОС в
//! канал приложения: обработчики `tray-icon`/`muda` зовёт WndProc на потоке
//! GPUI, они только кладут событие в канал — его разбирает `on_tray`/`on_menu`
//! из задачи-читателя в `mod.rs::handle`.

use super::{
    badge, confirm_database_change, confirm_database_change_with_text, confirm_connect_agents_text, conn, conn_update, descriptor_changed,
    ensure_publication_now, link, note_line, quit, republish_after_save, run_check, run_readiness, save_host, save_needs_confirm,
    save_tray_key, save_tray_keys, start_session, stop_session, connect_agents, tab_for_unsaved_switch, theme, toggle_agent, toggle_link,
    view_change, window, EnrollmentData, Ev, Kind, Line, LinkData, Tab, TrayState, Ui, TRAY_PNG,
};
use crate::cfg::Connection;
use crate::editors;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::App;
use std::sync::atomic::Ordering;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Текст пункта «Запускать при входе»: на Windows речь про вход в саму
/// Windows, иначе — просто про вход (нет чего-то другого, с чем спутать).
#[cfg(windows)]
const AUTOSTART_TEXT: &str = "Запускать при входе в Windows";
#[cfg(not(windows))]
const AUTOSTART_TEXT: &str = "Запускать при входе";

/// Трей: значок, пункт-переключатель (меняет надпись), подменю «Локальные
/// агенты» (независимые галочки по агенту), три пункта темы (отмечен ровно
/// один) и два пункта-галочки — автозапуск и автоподключение.
///
/// Режима работы и публикации базы здесь больше нет (решение владельца 1.11:
/// «публикация — поле соединения, и пункт меню убран вовсе»; тем же доводом
/// раньше ушёл режим) — переключатель в значке один на машину, а соединений
/// на машине несколько; обоими правит карточка окна (`panel::answer_card`,
/// `panel::answer_card`).
pub struct Tray {
    /// Доказательство поднятого GTK, с которым значок и был создан (`build`
    /// берёт его параметром). Лежит здесь, чтобы `pump` могла достаться
    /// только тому, у кого значок ЕСТЬ: прежде задача прокрутки запускалась
    /// безусловно и роняла безоконный `serve` — см. докстроку `Gtk`.
    gtk: Gtk,
    icon: TrayIcon,
    toggle: MenuItem,
    agents: [CheckMenuItem; 4],
    /// Само меню и раздел агентов в нём — чтобы раздел можно было убрать и
    /// вернуть на месте, а не гасить серым (решение владельца 30.10: «может
    /// скрывать это меню в туннельном режиме?», и его же изначальное «раздела
    /// нет»). `Menu` и `Submenu` в `muda` клонируемы (внутри `Rc`), а
    /// `Menu::remove`/`Menu::insert` правят живое меню — прежний комментарий
    /// здесь утверждал, что без пересборки меню это невозможно, и был неверен.
    menu: Menu,
    agents_submenu: Submenu,
    agents_pos: usize,
    agents_shown: std::cell::Cell<bool>,
    themes: [CheckMenuItem; 3],
    autostart: CheckMenuItem,
    autoconnect: CheckMenuItem,
}

/// Выбор темы → id пункта меню и наоборот.
const THEMES: [(theme::Choice, &str, &str); 3] = [
    (theme::Choice::System, "theme:system", "Системная"),
    (theme::Choice::Light, "theme:light", "Светлая"),
    (theme::Choice::Dark, "theme:dark", "Тёмная"),
];

/// Слова для журнальной строки о смене режима (`apply_mode`) — без
/// идентификаторов пунктов меню: пункта «Режим работы» больше нет (решение
/// владельца 1.11), а словами по-прежнему нужно что-то называть режим в
/// журнале. Режим пишет карточка окна (`panel::answer_card` → тут же,
/// `request_current_mode_change`).
const MODE_WORDS: [(&str, &str); 2] = [("tunnel", "Со второй стороной"), ("local", "Всё на одной машине")];

/// Набор локальных агентов живёт одним реестром в `editors::AGENTS`
/// (решение владельца 29.10, «Четыре локальных агента, и настраиваются они
/// по-разному») — здесь id пункта меню строится из `def.id` как
/// `agent:<id>`, по той же причине, по которой раньше был отдельный массив:
/// названы агентами, а не редакторами, человек работает с агентом внутри
/// Zed/pi/Claude Code/Codex, не с редактором как таким.
fn agent_menu_id(id: &str) -> String {
    format!("agent:{id}")
}

/// Заголовок подменю «Локальные агенты».
const AGENTS_SUBMENU: &str = "Локальные агенты";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuAction {
    /// Показать окно. ПУНКТ меню есть только на Linux: там значок не сообщает
    /// о щелчках (бэкенд appindicator), и левая кнопка открывает то же меню,
    /// так что иначе окно было бы не достать. А вот само ДЕЙСТВИЕ нужно на
    /// обеих системах: на Windows его просит вторая копия программы
    /// (`single_instance::serve_show_requests` ниже в `build`) — и просит
    /// именно этой дверью, чтобы окно поднималось тем же путём, что и по
    /// щелчку значка, а не чужими руками мимо GPUI.
    Open,
    Toggle,
    Check,
    /// Щелчок по галочке подменю «Локальные агенты» — несёт "zed" или "pi".
    Agent(&'static str),
    Theme(theme::Choice),
    Autostart,
    Autoconnect,
    Quit,
}

/// id пункта «Открыть окно» — одно написание на троих: сам пункт меню (Linux),
/// разбор щелчка (`menu_action`) и просьба второй копии (`build`). Три копии
/// строки «open» разошлись бы молча, а цена промаха здесь — окно, которое не
/// открылось, и ни слова о причине.
const OPEN: &str = "open";

/// id пункта меню → действие; незнакомый id (сепараторы под событие не
/// попадают вовсе) — `None`.
pub fn menu_action(id: &str) -> Option<MenuAction> {
    for (choice, theme_id, _) in THEMES {
        if id == theme_id {
            return Some(MenuAction::Theme(choice));
        }
    }
    for def in editors::AGENTS.iter() {
        if id == agent_menu_id(def.id) {
            return Some(MenuAction::Agent(def.id));
        }
    }
    match id {
        OPEN => Some(MenuAction::Open),
        "toggle" => Some(MenuAction::Toggle),
        "check" => Some(MenuAction::Check),
        "autostart" => Some(MenuAction::Autostart),
        "autoconnect" => Some(MenuAction::Autoconnect),
        "quit" => Some(MenuAction::Quit),
        _ => None,
    }
}

/// Как часто прокручивается главный цикл GTK на Linux (см. `pump`). Тик
/// приложения (секунда в работе, полминуты в покое) для меню слишком редок:
/// человек ждал бы отклика на щелчок.
#[cfg(target_os = "linux")]
pub const PUMP: std::time::Duration = std::time::Duration::from_millis(50);

/// **Доказательство, что GTK поднят.** Завести его может только `init`, и
/// `pump` живёт на нём — значит прокрутить цикл GTK, не подняв библиотеку,
/// нечем. Пустой и `Copy`: места не занимает, передаётся куда угодно.
///
/// Зачем тип, а не дисциплина (живой прогон 25.11, стенд на home-gpu).
/// Вопрос «поднят ли GTK» имел ДВА ответа: отказ `init`, который вызывающий
/// переживал словами («Значка в трее нет…», закон 5 спеки), и `pump`, которая
/// считала его поднятым всегда. Задача прокрутки запускалась безусловно — и
/// через 50 мс `gtk::events_pending()` роняла процесс паникой «GTK has not
/// been initialized». Безоконный `serve` при этом УЖЕ напечатал человеку
/// «Доступ к 1С включён: порты 7771 и 7781»: слова обещали работу, а процесс
/// уходил. На стенде из-за этого не держалась ни одна учётная запись.
#[derive(Clone, Copy)]
pub struct Gtk(());

impl Gtk {
    /// Разобрать накопившиеся события GTK, не блокируя поток: через них
    /// приходят щелчки по меню значка и ответы панели по DBus. Своего цикла у
    /// нас нет — его роль играет этот зов из задачи в `launch`.
    #[cfg(target_os = "linux")]
    pub fn pump(self) {
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
    }

    /// На остальных системах крутить нечего.
    #[cfg(not(target_os = "linux"))]
    pub fn pump(self) {}
}

/// На Linux значок рисует libappindicator, а это GTK-библиотека: без
/// `gtk::init()` первый же пункт меню роняет процесс («GTK has not been
/// initialized»). Зовётся до `build` и на том же потоке, где потом живёт
/// значок, — поэтому `pump` и окно остаются на одном потоке, и пересылать
/// между потоками нечего.
#[cfg(target_os = "linux")]
pub fn init() -> anyhow::Result<Gtk> {
    gtk::init().map(|()| Gtk(())).map_err(|e| anyhow::anyhow!("GTK не инициализирован: {e}"))
}

/// На остальных системах трею GTK не нужен — доказательство выдаётся сразу.
#[cfg(not(target_os = "linux"))]
pub fn init() -> anyhow::Result<Gtk> {
    Ok(Gtk(()))
}

/// Значок трея с бейджем состояния, байты RGBA — тестируемое ядро `icon`,
/// не трогает Win32.
fn icon_rgba(state: TrayState) -> Vec<u8> {
    let base = image::load_from_memory(TRAY_PNG).expect("tray png").to_rgba8();
    badge(&base, state).into_raw()
}

/// Значок трея с бейджем состояния.
pub fn icon(state: TrayState) -> Icon {
    let base = image::load_from_memory(TRAY_PNG).expect("tray png").to_rgba8();
    let (w, h) = base.dimensions();
    Icon::from_rgba(icon_rgba(state), w, h).expect("icon rgba")
}

/// Построить значок трея с меню и подписаться на события ОС — обработчики
/// шлют их в `tx`. Левый щелчок не открывает меню (оно только по правому).
/// `autostart_on`/`autoconnect_on` — начальные галочки, читает `launch`.
pub fn build(gtk: Gtk, tx: UnboundedSender<Ev>, choice: theme::Choice, autostart_on: bool, autoconnect_on: bool) -> anyhow::Result<Tray> {
    #[cfg(target_os = "linux")]
    let open = MenuItem::with_id(OPEN, "Открыть окно", true, None);
    let toggle = MenuItem::with_id("toggle", crate::gui::toggle_label(false), true, None);
    let check = MenuItem::with_id("check", "Проверить", true, None);
    // Начальные галочка и доступность — оба `false`: `launch` поправляет их
    // сразу после `build` (`Tray::set_agents`): здесь ни `Found`, ни режим ещё
    // не читали.
    let agent_items = editors::AGENTS.map(|def| CheckMenuItem::with_id(agent_menu_id(def.id), def.label, false, false, None));
    let agent_refs: Vec<&dyn IsMenuItem> = agent_items.iter().map(|i| i as &dyn IsMenuItem).collect();
    let agents_submenu = Submenu::with_items(AGENTS_SUBMENU, true, &agent_refs)?;
    let items = THEMES.map(|(c, id, text)| CheckMenuItem::with_id(id, text, true, c == choice, None));
    let theme_refs: Vec<&dyn IsMenuItem> = items.iter().map(|i| i as &dyn IsMenuItem).collect();
    let themes_submenu = Submenu::with_items("Тема", true, &theme_refs)?;
    let autostart = CheckMenuItem::with_id("autostart", AUTOSTART_TEXT, true, autostart_on, None);
    let autoconnect = CheckMenuItem::with_id("autoconnect", "Подключаться при запуске", true, autoconnect_on, None);
    let quit = MenuItem::with_id("quit", "Выход", true, None);
    let menu = Menu::with_items(&[
        #[cfg(target_os = "linux")]
        &open,
        #[cfg(target_os = "linux")]
        &PredefinedMenuItem::separator(),
        &toggle,
        &check,
        &PredefinedMenuItem::separator(),
        &agents_submenu,
        &themes_submenu,
        &autostart,
        &autoconnect,
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;
    let tray = TrayIconBuilder::new()
        .with_icon(icon(TrayState::Off))
        // Голое имя, без состояния: до первого `sync_tray` не известно ни
        // положение выключателя, ни режим, а прежнее «не подключён» обещало
        // знание, которого нет, да ещё словами связи — в локальном режиме
        // подключаться не к чему (находка 22 осмотра 10.11). Настоящий текст
        // приезжает первым же тиком (`Tray::set_tooltip`).
        .with_tooltip("1c-connect")
        .with_menu(Box::new(menu.clone()))
        .with_menu_on_left_click(false)
        .build()?;
    // Место раздела агентов считаем у готового меню, а не считаем пункты
    // глазами: на Linux впереди ещё два пункта, и число разъехалось бы с
    // кодом при первой же правке списка.
    let agents_pos = menu.items().iter().position(|k| k.id() == agents_submenu.id()).unwrap_or(menu.items().len());

    let t2 = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = t2.unbounded_send(Ev::Tray(e));
    }));
    // Просьба второй копии «покажи окно» входит той же дверью, что пункт
    // «Открыть окно»: выдумывать для неё второй путь показа значило бы завести
    // второе мнение о том, как окно открывается, — а прошлый «свой путь»
    // (`ShowWindow` по чужой ручке из второй копии) и был тем дефектом,
    // который здесь чинится: человек получал чёрный прямоугольник вместо окна.
    // Поток живёт до конца процесса, как и сам значок.
    let t3 = tx.clone();
    crate::single_instance::serve_show_requests(move || {
        let _ = t3.unbounded_send(Ev::Menu(MenuEvent { id: tray_icon::menu::MenuId(OPEN.to_string()) }));
    });
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = tx.unbounded_send(Ev::Menu(e));
    }));

    let themes = [items[0].clone(), items[1].clone(), items[2].clone()];
    let agents = [agent_items[0].clone(), agent_items[1].clone(), agent_items[2].clone(), agent_items[3].clone()];
    Ok(Tray {
        gtk,
        icon: tray,
        toggle,
        agents,
        themes,
        autostart,
        autoconnect,
        menu,
        agents_submenu,
        agents_pos,
        agents_shown: std::cell::Cell::new(true),
    })
}

impl Tray {
    /// Доказательство поднятого GTK — тому, кто крутит его цикл. Отдаётся
    /// копией: тип пустой, а право на `pump` этим и ограничено — значок есть,
    /// значит библиотека поднята.
    pub fn gtk(&self) -> Gtk {
        self.gtk
    }

    /// Значок badge(state) и надпись переключателя (`gui::toggle_label` — предмет, а не причина отказа).
    /// Подсказку `set_state` не трогает: `TrayState` одно на троих (занят,
    /// подключён, нет связи) и само по себе не знает фазу операции — её
    /// несёт только `tray_tooltip`, и каждый зовущий (`set_link`, `run_op`,
    /// `Ev::Done`, тик) сам зовёт `set_tooltip` следом тем же текстом, иначе
    /// занятость при поднятой связи осталась бы с «не подключён».
    /// `locked` — холодный замок заперт (`gui::gate::cold_gate`): пункт
    /// включения недоступен ровно тогда же, когда переключатель в окне,
    /// а причина едет в подсказку значка (`gui::tray_tooltip`).
    pub fn set_state(&self, state: TrayState, on: bool, locked: bool) {
        let _ = self.icon.set_icon(Some(icon(state)));
        self.toggle.set_text(crate::gui::toggle_label(on));
        self.toggle.set_enabled(toggle_enabled(locked, on));
    }

    /// Подсказка трея произвольным текстом (`tray_tooltip`) — единственный
    /// источник, который её меняет.
    pub fn set_tooltip(&self, text: &str) {
        let _ = self.icon.set_tooltip(Some(text));
    }

    /// Отмечает ровно один пункт подменю «Тема».
    pub fn set_theme(&self, choice: theme::Choice) {
        for (item, (c, ..)) in self.themes.iter().zip(THEMES) {
            item.set_checked(c == choice);
        }
    }

    /// Галочки и доступность подменю «Локальные агенты» — зовётся при
    /// запуске и при каждой смене режима (решение владельца: доступность
    /// обязана обновляться на ходу, а не только при старте — режим можно
    /// сменить в карточке текущего соединения без перезапуска окна). Галочка стоит
    /// только на `Found::Ours` (`agent_checked`), доступность — агенты живут
    /// на этой машине (`agents_live_here`) и агент на машине вообще есть
    /// (`agent_available`): там, где агентов настраивает не наше меню (точка
    /// входа образа), и отсутствующего агента галочкой не включить. Состояние
    /// у всех четырёх читается с диска — у файловых агентов свой файл
    /// настроек, у CLI-агентов тот, в который пишет их CLI (`Setup::look`):
    /// цикл по реестру один, разница спрятана там. Опрос самих CLI отсюда
    /// убран — замер 30.10 дал 17–22 с замершего окна на один проход этого
    /// цикла (подробности у `editors::look_cli_agent`).
    ///
    /// Галочка отражает ОДНУ половину — записи MCP (решение владельца 31.10,
    /// повод 2): записи наши — галочка стоит, что бы сейчас ни лежало в доме
    /// навыков. Навыки не условие работы инструментов, и проблема с ними
    /// называется строкой журнала (`gui::skill_line`, `gui::refresh_line`), а
    /// не снятой галочкой. Та же половина, что у факта набора
    /// (`verify::cheap` → `local_editor_mcp_fact`): расходиться им нельзя.
    pub fn set_agents(&self) {
        // Раздел не гаснет серым, а исчезает — решение владельца 30.10,
        // увидевшего четыре серых пункта и спросившего «может скрывать это
        // меню в туннельном режиме?»; оно же было его изначальным «раздела
        // нет». Серый раздел ничего не сообщал: ни что агенты есть, ни чего с
        // ними делать, — а вопрос «почему серо» задавал каждому, кто его
        // открыл. Диск при этом не читаем вовсе: лишний поход за знанием,
        // которого всё равно не покажем.
        let live = true;
        if live != self.agents_shown.get() {
            let changed = if live {
                // Вернуть на прежнее место, а не в конец: раздел стоит перед
                // «Темой», и переключение режима не повод тасовать меню.
                // Не вышло (меню короче, чем было) — лучше в конец, чем нигде.
                self.menu.insert(&self.agents_submenu, self.agents_pos).or_else(|_| self.menu.append(&self.agents_submenu)).is_ok()
            } else {
                self.menu.remove(&self.agents_submenu).is_ok()
            };
            if changed {
                self.agents_shown.set(live);
            }
        }
        if !live {
            return;
        }
        let exe = std::env::current_exe().ok();
        for (item, def) in self.agents.iter().zip(editors::AGENTS.iter()) {
            let present = def.setup.present();
            let found = match &exe {
                Some(exe) => def.setup.look(exe),
                None => Ok(editors::Found::Missing),
            };
            item.set_checked(agent_checked(&found));
            item.set_enabled(agent_available(present));
        }
    }
}

/// Галочка одного агента стоит только на `Found::Ours` — остальные
/// состояния (`Missing`/`Absent`/`Foreign`) из галочки неотличимы нарочно:
/// решение владельца — молчание про детали в меню, причина отказа идёт
/// отдельно, строкой в журнал, не текстом пункта.
///
/// Нечитаемое состояние (`Err` — файл агента есть, а разобрать его не вышло)
/// — тоже снятая галочка при доступном пункте: это не `Ours` и не `Absent`, и
/// меню тут выбирает молчать, а не красить. Отказ человек увидит словами при
/// щелчке — `setup_cli`/`teardown_cli` на нечитаемом состоянии CLI не зовут
/// вовсе и называют причину.
fn agent_checked(found: &Result<editors::Found, String>) -> bool {
    matches!(found, Ok(editors::Found::Ours))
}

/// Доступен ли пункт меню одного агента: агенты живут на этой машине
/// (`editors::agents_live_here` — один предикат на трей, на факт набора и на
/// тихую доставку навыков при запуске окна; счёт потребителей держать здесь
/// в согласии с его собственной докстрокой) и
/// агент на машине вообще есть — отсутствующего агента показываем
/// недоступным, а не прячем вовсе: набор агентов расширяется, и серый пункт —
/// единственный способ человеку узнать, что агент вообще поддерживается.
fn agent_available(present: bool) -> bool {
    present
}

/// Состояние значка по точке карточки: трей следует тому же порядку
/// разрешения (спека, «Трей живёт по тем же правилам»), а считать его дважды
/// незачем — порядок уже разобран в `panel::card`, значку остаётся перевести
/// точку в своё состояние. Отсюда и «при идущей операции побеждает операция»:
/// точка в этот момент уже `Dot::Busy`.
///
/// Провал вердикта — своё, четвёртое состояние значка (`TrayState::Warn`,
/// оранжевый бейдж): «не всё готово» нельзя спутать ни с «занято», ни с
/// «всё хорошо». Отказ (`Dot::Down`) показывается серым, как и выключенное
/// обслуживание: своего цвета у него нет и не было — причину человек читает
/// в подсказке значка.
pub fn tray_state_of(dot: super::Dot) -> TrayState {
    match dot {
        super::Dot::Up => TrayState::Up,
        super::Dot::Busy => TrayState::Busy,
        super::Dot::Warn => TrayState::Warn,
        super::Dot::Off | super::Dot::Down => TrayState::Off,
    }
}

/// Ждёт ли решения человека хоть одна карточка — ОДНА мера на оба рода стука,
/// партнёра и агента: оба уже сходятся в одном состоянии контракта
/// (`Contract::Waiting`, довод — в его докстроке: «человек ждёт одного и того
/// же, чтобы ответить»), и `link::waits_for_answer` читает ровно это
/// состояние, не разбирая, кто стучится.
///
/// **Заведена этой задачей — шаг 1 брифа нашёл дыру.** `tray_state_now` до
/// неё переводила в бейдж точку `panel::card`, а та считает её по ТРАНСПОРТУ
/// (`link: &State`, один на машину) и вердикту готовности — про `Enroll`
/// (кто сейчас ждёт зачисления) она не знает вовсе. Значит ни код партнёра,
/// ни стук агента до сих пор значка не поднимали: окно, свёрнутое в трей,
/// обещало тишину про оба рода стука одинаково, не только про гостя. Отсюда
/// и форма решения — не отдельный признак для агента, а одна проверка по
/// ВСЕМ соединениям сразу, той же мерой, что уже поднимает строку списка
/// (`link::list`).
pub(crate) fn anything_knocking(ui: &Ui, d: &LinkData, en: &EnrollmentData) -> bool {
    let current = ui.cfg.current().name.clone();
    ui.cfg.connections.iter().any(|c| {
        let transport = link::transport_of(&current, &d.link, &c.name);
        let e = super::panel::enroll_facts(ui, d, en, &c.name);
        link::waits_for_answer(transport.as_ref(), &e)
    })
}

/// Стук, который обязан перебить и значок, и подсказку, — но не занятость:
/// ни идущую операцию (`LinkData::progress`), ни идущую проверку без карточки хода
/// (`LinkData::busy` — «Проверить»), тем же правилом «операция побеждает», каким
/// уже живёт `panel::card`. Одна функция на обе дороги (`tray_state_now` в
/// `mod.rs` и подсказка в `sync_tray`), а не её условие, переписанное
/// дважды, — второй счёт одного вопроса уже стоил этой ветке шести находок.
///
/// **Круг правок 1, Important ревью.** Прежняя редакция спрашивала только
/// `LinkData::progress.is_none()` — тот же признак, что держит `panel::card`
/// (значок), но не тот, что держит сам `tray_state_now` (он гасит занятость
/// РАНЬШЕ, проверкой `LinkData::busy.is_some()`, и к карточке за `progress` даже не
/// доходит). «Проверить» ставит `LinkData::busy` БЕЗ `LinkData::progress`: значок уже
/// говорил «Проверяю…» (жёлтый, по `LinkData::busy`), а подсказка — эту функцию
/// позвав напрямую из `sync_tray`, в обход занятости значка — успевала
/// отдать слова стука: два органа одного окна говорили разное одновременно.
/// Добавленная проверка `LinkData::busy.is_none()` — тот же признак, что у значка,
/// не второй его пересчёт.
pub(crate) fn knocking_now(ui: &Ui, d: &LinkData, e: &EnrollmentData) -> bool {
    d.busy.is_none() && d.progress.is_none() && anything_knocking(ui, d, e)
}

/// Слова подсказки значка, когда стучится партнёр или агент — одни на
/// обоих: контракт зовёт их общее ожидание одним словом
/// (`contract_word(Contract::Waiting)`), и подсказка не заводит для трея
/// второго словаря. Называет ПРЕДМЕТ (чего просят) и куда за ответом —
/// окно; кто именно стучится, тут не говорится вовсе: имя, отпечаток и
/// разбор заявки — дело раскрытой карточки, не значка (закон окна 6).
pub(crate) fn knock_tooltip() -> String {
    let what = crate::contract::contract_word(crate::contract::Contract::Waiting).unwrap_or("ждёт разрешения");
    format!("1c-connect: {what} — откройте окно")
}

/// Доступен ли пункт включения: трей живёт по тем же правилам, что окно
/// (спека, «Трей живёт по тем же правилам») — замок запирает только включение,
/// выключить обслуживание можно всегда. Обратная сторона `panel::switch_locked`
/// без хода операции: нативный пункт меню идущая операция не запирала и
/// раньше, её держит `mode_change_blocked` и сам `toggle_link`.
fn toggle_enabled(locked: bool, on: bool) -> bool {
    on || !locked
}

/// Операция, проверка или публикация идёт — тем же критерием, что блокирует
/// «Сохранить» (`panel::can_save`) и переключатель (`Switch::disabled`).
/// Смена режима посреди неё переписала бы конфигурацию и перезапустила
/// сеанс под её ногами — у смены режима этой защиты не было (находка
/// целостного ревью).
///
/// `LinkData::publishing.is_some()` — круг починки 5 задачи 16, ruling а: идущая
/// публикация — та же гонка, что идущая операция, только над httpd, а не
/// над toml, и дёргать текущее соединение (переключение, смена режима)
/// посреди неё нельзя — результат публикации, пришедший уже после
/// переключения, мог бы лечь на прежнюю базу. Один счёт на обе двери
/// (`request_current_mode_change`, `request_connect_agents`), не два
/// похожих.
///
/// `pub(crate)` с круга починки 1 задачи 2 плана «Карточка публикации и
/// удаление» (Minor 5 ревью): `save::delete_blocked_reason` зовёт её же, а
/// не свою копию тройного `||` — второй счёт того же самого молча
/// разошёлся бы с этим, когда здесь появится четвёртое поле занятости.
pub(crate) fn mode_change_blocked(d: &LinkData) -> bool {
    d.busy.is_some() || d.progress.is_some() || d.publishing.is_some()
}

/// Слово о том, что идёт прямо сейчас — для отказа подключить агентов
/// словами (круг починки 5 задачи 16, ruling а: «отказ называет, что
/// именно идёт»). Зовётся только когда `mode_change_blocked` уже сказала
/// «да» — порядок проверки внутри тот же, что у неё: операция (есть
/// карточка хода) важнее проверки (занято без карточки хода), а публикация
/// проверяется последней — её одну можно начать и без операции/проверки.
pub(crate) fn busy_now_word(d: &LinkData) -> &'static str {
    if d.progress.is_some() {
        "операция"
    } else if d.busy.is_some() {
        "проверка"
    } else {
        "публикация базы"
    }
}

/// Отказ «сейчас занято» — ОДНА фраза на все двери, которые отказывают по
/// этой причине (требование ревью всей ветки к отложенному: фраза разошлась
/// по дереву в пяти местах — `panel::perform_axis` дважды (смена режима и
/// смена публикации), `save::delete_blocked_reason`, `connect_agents_decision`
/// и сама `request_connect_agents` — и хвосты у них уже не совпадали: где-то точка, где-то нет, где-то «повторите» без
/// названного действия вовсе).
///
/// Имена здесь выверены зовами 25.11: прежняя редакция называла
/// `panel::answer_card` дважды, а фраза живёт уже не там — комментарий
/// отстал от переезда.
///
/// `retry` — ЧТО повторить, уже готовыми словами для человека («удаление»,
/// «смену режима», «подключение агентов»): различается только оно, вся
/// остальная формулировка одна и правится в одном месте. Называется в нём
/// ДЕЙСТВИЕ, а не подпись органа (довод — у `CONNECT_AGENTS`).
pub(crate) fn busy_refusal(d: &LinkData, retry: &str) -> String {
    format!("Сейчас идёт {} — подождите её завершения и повторите {retry}.", busy_now_word(d))
}

/// Поднимать ли сеанс ОБРАТНО после того, как его погасили, а дело не
/// вышло, — и слова человеку, когда поднять нельзя (Important 1 ревью всей
/// ветки). `None` — поднимать; `Some(слова)` — не поднимать и сказать.
///
/// Нужна удалению карточки: проводка окна гасит сеанс ДО записи (`Ui` без
/// `App` сеансом не управляет), а путей отказа после гашения четыре — два
/// блока одним именем в правленом руками файле, изменившийся файл, отказ
/// чтения, отказ записи. На любом из них карточка остаётся на месте, а
/// обслуживание уже погашено: агент отваливается, и человеку никто не
/// говорит, почему.
///
/// Счёт — тот же `should_raise_session`, что у перецикла (`recycle_session`),
/// и по той же причине: выключенное обслуживание обязано остаться
/// выключенным, а поднимать туннель поверх защёлкнувшегося замка значило бы
/// показать зелёное «Подключён» при отказе каждому вызову.
pub(crate) fn session_back_refusal(was_enabled: bool, mode: &str, gate: Option<&str>) -> Option<String> {
    if should_raise_session(was_enabled, mode, gate) {
        return None;
    }
    // Слова называют состояние, а не причину отказа: причину человек уже
    // прочитал строкой выше (её сказал тот, кто отказал).
    Some("Обслуживание базы выключено — включите его заново, когда разберётесь с отказом выше".to_string())
}

/// Поднимать ли сеанс после смены режима. Замок к этому моменту уже
/// пересчитан (`save_host` → `run_readiness` → `refresh_gate`), и если он
/// защёлкнулся, обслуживание уже погашено.
///
/// В туннельном режиме сеанс и есть обслуживание: поднять туннель поверх
/// погашенного флага значило бы показать зелёное «Подключён», пока мост
/// отказывает каждому вызову — ровно находка S5 итогового ревью. В локальном
/// режиме слушатели держат порты всегда, независимо от замка и
/// переключателя: иначе агент получил бы отказ соединения вместо причины
/// (спека: «Пока замок заперт, агент получает отказ с причиной»).
fn raise_session_after_mode_change(mode: &str, gate: Option<&str>) -> bool {
    mode == "local" || gate.is_none()
}

/// Поднимать ли сеанс после перецикла (`recycle_session`) — MEDIUM ревью
/// круга починки 4 задачи 16: `raise_session_after_mode_change` одна не
/// видит выключатель, и переключение текущего при ВЫКЛЮЧЕННЫХ MCP поднимало
/// сеанс, обходя единственное, что человек может нажать без окна. Живой
/// сеанс можно перезапустить; выключенный обязан остаться выключенным —
/// `was_enabled` читается ДО перецикла (сам перецикл `enabled` не трогает,
/// так что «до» и «во время» здесь одно и то же значение).
fn should_raise_session(was_enabled: bool, mode: &str, gate: Option<&str>) -> bool {
    was_enabled && raise_session_after_mode_change(mode, gate)
}

/// Какой станет карточка ТЕКУЩЕГО соединения при смене режима — чистое ядро
/// `apply_mode`, вынесенное отдельно нарочно (круг починки 1 задачи 12,
/// Important 1): гарнеса `gpui::test` в этом ящике нет вовсе (см. докстроку
/// `the_publication_door_counts_busy_with_the_same_single_count_and_word` в
/// тестах ниже), и `apply_mode` (ей нужен живой `App`) без него не позвать —
/// значит и находку владельца здесь можно закрыть тестом только вынеся
/// решение в функцию без `App`.
///
/// **«Всё на одной машине» — третий ответ вопроса «Это соединение», и он
/// задаёт ОБЕ оси сразу** — тем же правилом, которым нетекущую карточку уже
/// лечит `panel::answer_card` → `gui::set_keys` (задача 12). У
/// ТЕКУЩЕЙ карточки обе оси идут в ОДНОЙ записи `save_host` — она и так
/// пишет карточку целиком, — значит честнее всего поправить именно то, что
/// `save_host` получает на вход: `base_here` входит в карточку ДО вызова, а
/// не отдельной записью после него. Без этой правки владелец (у него
/// карточка была ТЕКУЩЕЙ) видел бы находку 9.11 даже после починки
/// нетекущей карточки — `mode` менялся бы, `base_here` оставался прежним.
///
/// Уход ИЗ локального режима эту ось не трогает: «Где база» — отдельный
/// переключатель («Здесь»/«На той стороне», `answer_card`), и у
/// текущей карточки он им и остаётся — пара здесь только у входа в «одна
/// машина», симметрично тому, что у нетекущей карточки пары нет при выходе
/// (там парой идёт роль+режим, не база+режим).
fn host_for_mode_change(current: &Connection, mode: &str) -> Connection {
    let mut host = current.clone();
    host.mode = mode.into();
    if mode == "local" {
        host.base_here = true;
    }
    host
}

/// Исход `write_mode` — три разных хвоста для `apply_mode`, не два: отказ
/// `save_host` ещё не значит «ничего не записано» (точечный путь мог
/// спасти намерение), и ветка, где спасти не удалось НИКАК, — третья, не
/// то же самое, что вторая (круг починки 2 задачи 12, Minor 4).
#[derive(Debug)]
enum ModeWrite {
    /// `save_host` прошла — файл и память согласны на обеих осях.
    Saved,
    /// `save_host` отказала (текст — `why`), но намерение всё равно легло в
    /// файл точечной записью (`save_tray_key`/`save_tray_keys`) — то же
    /// правило, что у публикации: выбор режима — намерение человека, а не
    /// действие над базой, и обязан сработать даже на пустых полях свежего
    /// комплекта.
    Unsaved(String),
    /// Отказала и точечная запись (текст — её собственная ошибка): файл
    /// остался прежним, а память — уже нет (мутация ниже безусловна, тем же
    /// приёмом, что был у одного `mode` до этой задачи).
    Failed(String),
}

/// Пишет `mode` (и, при входе в «одна машина», `base_here`) ТЕКУЩЕГО
/// соединения — половина `apply_mode` без `App`, вынесенная отдельно ровно
/// затем, чтобы находку владельца здесь закрыл тест (гарнеса `gpui::test` в
/// этом ящике нет вовсе, см. докстроку
/// `the_publication_door_counts_busy_with_the_same_single_count_and_word`
/// ниже, и `apply_mode` — `cx: &mut App` — без него не позвать).
///
/// **Круг починки 2, Important 1 — настоящая находка была не в
/// `host_for_mode_change`, а в строке `current.base_here = host.base_here`
/// ниже.** `save_host` (`save.rs`) сама перетирает `host.base_here`
/// значением из `ui.cfg.current().base_here` — тем же приёмом, что и
/// `host.mode = ui.cfg.current().mode.clone()` чуть выше по её же телу
/// (перенос «того, чего форма не несёт»): это значит, что НЕ мутация
/// `ui.cfg` здесь, а именно то, что УЖЕ лежит в `ui.cfg.current()` к
/// моменту вызова `save_host`, решает, что уйдёт на диск. Тест круга 1
/// (`entering_local_mode_pulls_base_here_along_in_the_same_record`) проверял
/// только `host_for_mode_change` — чистую функцию, боевой путь которую
/// вообще не обязан звать напрямую, — и остался бы зелёным, если эту
/// строку вырезать: находка владельца тихо вернулась бы. Новый тест ниже
/// (`applying_local_mode_writes_base_here_in_cfg_and_on_disk`) гоняет
/// `write_mode` целиком, то есть ровно ту строку.
fn write_mode(cx: &mut App, mode: &str) -> ModeWrite {
    let host = host_for_mode_change(cx.global::<Ui>().cfg.current(), mode);
    // Критическая находка круга починки 1 задачи 16, другой конец: открытая
    // карточка держит СВОЙ снимок режима (`Panel::original`), и после
    // записи ниже его надо перевязать — тем же `sync_card_topology`, что
    // зовёт и переключатель «Это соединение» в карточке
    // (`request_current_mode_change`). Мутация памяти — БЕЗУСЛОВНАЯ, до
    // попытки записи и независимо от её исхода (см. `ModeWrite::Failed`):
    // тем же приёмом, каким до этой задачи жил один `mode` (докстрока
    // `apply_mode` ниже).
    let ui = cx.global_mut::<Ui>();
    ui.cfg.current_mut().mode = host.mode.clone();
    ui.cfg.current_mut().base_here = host.base_here;
    let saved = save_host(cx, host);
    match saved {
        Ok(()) => ModeWrite::Saved,
        Err(why) => {
            // Та же развязка, что у публикации, и по той же причине: выбор
            // режима — намерение человека, а не действие над базой, и на
            // свежем комплекте с пустыми полями он обязан сработать. Память
            // тут не годится: окно перечитывает файл на каждом показе.
            //
            // Пара ключей, не один (круг починки 1 задачи 12, Important 1):
            // вход в «одна машина» — та же ось записи, что у удачного пути
            // выше, и половинчатая запись здесь оставила бы файл в том же
            // противоречии, которое нашёл владелец, просто на отказе вместо
            // удачи.
            let ui = cx.global_mut::<Ui>();
            let tray_result = if mode == "local" {
                save_tray_keys(ui, &[("mode", mode), ("base_here", "true")])
            } else {
                save_tray_key(ui, "mode", mode)
            };
            match tray_result {
                Ok(()) => ModeWrite::Unsaved(why),
                Err(e) => ModeWrite::Failed(e),
            }
        }
    }
}

/// Записать новый режим и поднять сеанс заново. Зовётся после согласия
/// человека (`confirm_database_change`), поэтому `ui.cfg.current().mode` правится
/// здесь (внутри `write_mode`), а не до вопроса: `save_host` берёт режим из
/// текущих параметров и иначе переписал бы его обратно.
///
/// **Три исхода `write_mode`, три разных хвоста** (круг починки 2, Minor
/// 4): раньше у `ModeWrite::Failed` стоял досрочный `return`, пропускавший
/// перевязку карточки (`sync_card_topology`) и перерисовку
/// (`cx.refresh_windows()`) — ровно то, что получают оба соседних исхода.
/// Без них открытая карточка держала бы СТАРЫЙ снимок режима, пока
/// `ui.cfg.current()` уже новый (мутация в `write_mode` безусловна) — третье
/// несогласованное состояние вдобавок к файлу, которого не задевает ни один
/// из трёх путей записи. Поэтому все три исхода падают в общий хвост внизу.
///
/// **Перецикл сеанса (`recycle_session`) — НЕ зовём на `Failed` нарочно.**
/// И без него карточка расходится с памятью на отрисовке, но `recycle_session`
/// гасит и поднимает сеанс на параметрах, не записанных НИГДЕ — ни полной
/// проверкой, ни точечным запасным путём, — а провалившаяся правка не повод
/// рвать живое соединение. То же рассуждение верно и для соседа, `Unsaved`:
/// там сеанс тоже не перецикливается (только `tray.set_agents`/`tab`/
/// `show_window`), и это не упущение этого круга, а давняя граница того же
/// рассуждения — полная готовность/замок пересчитываются только на
/// `save_host`, прошедшей целиком.
fn apply_mode(cx: &mut App, mode: &'static str) {
    // Имя — ДО вызова `write_mode`: при отказе (`Unsaved`/`Failed`) имя
    // текущего соединения не меняется, но брать его стоит из одного места,
    // а не по разным путям match.
    let name = cx.global::<Ui>().cfg.current().name.clone();
    match write_mode(cx, mode) {
        ModeWrite::Saved => {
            // Тревный значок, готовность/замок, гашение и подъём сеанса —
            // общий хвост с переключением текущего соединения (Critical
            // ревью круга починки 2 задачи 16, `recycle_session`).
            recycle_session(cx);
            let mut label = mode;
            for (m, text) in MODE_WORDS {
                if m == mode {
                    label = text;
                }
            }
            note_line(cx, Line { kind: Kind::Ok, text: format!("режим работы: {}", label.to_lowercase()) });
        }
        ModeWrite::Unsaved(why) => {
            let label = MODE_WORDS.iter().find(|(m, _)| *m == mode).map(|(_, t)| *t).unwrap_or(mode);
            note_line(cx, unsaved_switch_line("режим работы", label, why));
            if let Some(tray) = &cx.global::<Ui>().tray {
                tray.set_agents();
            }
            view_change(cx, |v| v.set_tab(tab_for_unsaved_switch()));
            window::show_window(cx);
        }
        ModeWrite::Failed(e) => {
            note_line(cx, Line { kind: Kind::Fail, text: e });
            // Minor 4 круга починки 2: раньше здесь стоял `return` — падаем
            // дальше, в общий хвост, как и два соседних исхода (докстрока
            // выше).
        }
    }
    // Кадра не просим: перевязка снимка зовёт его сама (`sync_card_topology` →
    // `cx.notify()` панели), вкладка — своим ответом выше, а каждый исход
    // приезжает своей строкой журнала.
    super::panel::sync_card_topology(cx, &name);
}

/// Перецикл сеанса на уже переписанных параметрах — общий хвост смены
/// режима (`apply_mode`) и переключения текущего соединения
/// (`apply_connect_agents`, Critical ревью круга починки 2 задачи 16).
/// Пересчёт готовности и замка (`run_readiness`) — ПЕРВЫМ: от него зависит
/// и `LinkData::gate`, который читает `raise_session_after_mode_change` ниже, и
/// сама карточка состояния. Для смены режима это второй такой пересчёт
/// подряд (первый уже сделал `save_host` внутри себя) — цена заведомо
/// меньше третьего пути записи, а для переключения текущего он единственный
/// (`save::connect_agents` сама по себе ничего не пересчитывает, это и есть
/// находка ревью).
///
/// Имя `raise_session_after_mode_change` осталось от режима, а смысл шире —
/// «можно ли обслуживать на только что записанных параметрах», и он
/// буквально годится переключению текущего: замок один на машину, не на
/// повод смены.
///
/// Подъём сеанса в конце — через `should_raise_session`, а не напрямую
/// через `raise_session_after_mode_change` (MEDIUM ревью круга починки 4):
/// выключенное обслуживание обязано остаться выключенным, и перецикл не
/// обходит переключатель.
fn recycle_session(cx: &mut App) {
    run_readiness(cx);
    if let Some(tray) = &cx.global::<Ui>().tray {
        // Раздел «Локальные агенты» обновляется тут же (задача «Управление переехало в трей»).
        tray.set_agents();
    }
    // Параметры сеанса (база, логин, пароль, транспорт) — целиком
    // собственность ТЕКУЩЕГО соединения, и после любой правки старый сеанс
    // недействителен; `stop_session` безвредна, если сеанса и не было.
    stop_session(cx);
    let ui = cx.global::<Ui>();
    let was_enabled = ui.enabled.load(Ordering::Relaxed);
    let mode = ui.cfg.current().mode.clone();
    let gate = conn(cx).gate.clone();
    if should_raise_session(was_enabled, &mode, gate.as_deref()) {
        if let Err(e) = start_session(cx) {
            note_line(cx, Line { kind: Kind::Fail, text: e });
        }
    }
}

/// Исходы просьбы «подключить агентов» — чистое ядро `request_connect_agents`,
/// под тестом без гарнеса (Critical ревью круга починки 2 задачи 16: тест
/// обязателен, а GPUI-гарнеса в дереве нет).
///
/// **Короткого пути «параметры совпали — не перецикливаем» здесь НЕТ** — в
/// отличие от `request_current_mode_change`, которая пропускает перецикл,
/// когда новый режим равен старому. Ровно это отсутствие и было находкой
/// ревью: параметры сеанса берутся из работающей базы ЦЕЛИКОМ (база,
/// логин, пароль, папка, транспорт), и сравнивать здесь не с чем —
/// подключение само по себе и есть смена всех их разом, даже когда режим
/// у обеих карточек один.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ConnectAgentsOutcome {
    /// Идёт операция (`mode_change_blocked`) — дёргать работающую базу
    /// посреди обмена с базой нельзя, вопрос не успевает.
    Blocked,
    /// **Карточке нечем работать** — отказ словами, названными `need::said`
    /// (задача 5, закон окна «где уместно, а где нет»). Подключение к пустой
    /// карточке отняло бы работу у той, что работает, и не дало бы взамен
    /// ничего. Слова приезжают готовыми: мера заполненности одна на продукт,
    /// и своей здесь не считается.
    Needed(String),
    /// То же основание, что у `save_needs_confirm` при «Сохранить» — один
    /// диалог на оба повода, не два текста об одном и том же.
    NeedsConfirm,
    /// Ничего не мешает — применяем сразу.
    Proceed,
}

/// Порядок отказов — по важности для человека, тем же правилом, что у
/// `save::delete_blocked_reason`: идущая работа важнее незаполненных полей —
/// она кончится сама, а поля человек правит прямо сейчас и всё равно получит
/// про них отказ следующим щелчком.
pub(crate) fn connect_agents_outcome(blocked: bool, needed: Option<String>, needs_confirm: bool) -> ConnectAgentsOutcome {
    if blocked {
        ConnectAgentsOutcome::Blocked
    } else if let Some(why) = needed {
        ConnectAgentsOutcome::Needed(why)
    } else if needs_confirm {
        ConnectAgentsOutcome::NeedsConfirm
    } else {
        ConnectAgentsOutcome::Proceed
    }
}

/// **Подключить агентов к этой информационной базе — ОДНА дорога, и других у окна нет** (задача 5). Полоз строки (`panel::Work`)
/// зовёт её, и больше её не зовёт никто: ни меню, ни подвал, ни значок.
///
/// Запись сама по себе — ОДИН ключ в настройках и `ui.cfg`, не больше (`save::connect_agents`, перевод — у переходника,
/// `access::connect_my_agents_to`), а сеанс в окне один и до круга починки 2 задачи 16 оставался поднятым с параметрами ПРЕЖНЕЙ
/// базы: другая база, другой логин, другой транспорт — агент продолжал бы молча отвечать не из той базы, которую показывает окно.
/// Поэтому дорога несёт всё: отказ под идущей операцией, границу пустой карточки, вопрос про смену базы, гашение и подъём сеанса,
/// публикацию.
///
/// **Отказы говорят СЛОВАМИ, и говорит их она сама** (задача 5). Прежде отказ писал вызывающий, читая возвращённый `false`, —
/// а вызывающих стало ровно два, и второй (полоз) о нём не знал: щелчок посреди операции не делал ничего и не говорил ничего.
/// Возвращать отсюда нечего: единственный зовущий — полоз, и решать ему не о чем.
///
/// **Граница пустой карточки — здесь, на дороге, а не у органа** (закон окна, «где уместно, а где нет»; повод — живое окно 8.12,
/// где пустая только что заведённая карточка звала к себе агентов). Подключение к ней отняло бы работу у той, что работает, и не
/// дало бы взамен ничего. Мера заполненности одна на продукт (`need::said`, `Deed::Serve` — то же дело, что у «Включить»), а слова
/// отказа едут в журнал: ровно так же окно отвечает на щелчок по запертому выключателю (решение владельца 9.11).
pub(crate) fn request_connect_agents(cx: &mut App, name: &str) {
    let blocked = mode_change_blocked(conn(cx));
    let ui = cx.global::<Ui>();
    // Имени может не быть в списке (опечатка, файл изменился руками, пока
    // окно было открыто) — у `save::connect_agents` уже есть свой осмысленный
    // отказ словами, и спрашивать «переключить?» о карточке, которой нет,
    // незачем: вопрос относится к базе, а не к ошибке адресации.
    let Some(new_host) = ui.cfg.by_name(name).cloned() else {
        if blocked {
            note_line(cx, Line { kind: Kind::Fail, text: busy_refusal(conn(cx), CONNECT_AGENTS) });
            return;
        }
        apply_connect_agents(cx, name);
        return;
    };
    // Круг починки 3 задачи 16: механизм решения «спрашивать ли» —
    // `save_needs_confirm`/`save_question`, тот же, что у «Сохранить» и у
    // смены режима, но СЛОВА свои: человек подключал агентов, а не сохранял,
    // и вопрос про сохранение здесь был бы неправдой — неправильный вопрос
    // учит жать «да» не читая, это хуже отсутствия вопроса.
    let old_path = ui.cfg.current().base_path.clone();
    let needed = crate::need::said(crate::need::Deed::Serve, &new_host);
    match connect_agents_outcome(blocked, needed, save_needs_confirm(cx.global::<Ui>(), conn(cx), &new_host)) {
        // Отказ называет, что именно идёт, а не одно общее «операция»: `busy_now_word` читает тот же счёт, которым отказала
        // `mode_change_blocked`, другого расчёта не заводим. Сама фраза — одна на все двери (`busy_refusal`).
        ConnectAgentsOutcome::Blocked => note_line(cx, Line { kind: Kind::Fail, text: busy_refusal(conn(cx), CONNECT_AGENTS) }),
        ConnectAgentsOutcome::Needed(why) => note_line(cx, Line { kind: Kind::Fail, text: why }),
        ConnectAgentsOutcome::Proceed => apply_connect_agents(cx, name),
        ConnectAgentsOutcome::NeedsConfirm => {
            if cx.global::<Ui>().window.is_none() {
                apply_connect_agents(cx, name);
                return;
            }
            window::show_window(cx);
            let Some(w) = cx.global::<Ui>().window else { return };
            let owned = name.to_string();
            let (message, detail) = confirm_connect_agents_text(name, &old_path, &new_host.base_path);
            let _ = w.update(cx, |_, window, cx| {
                confirm_database_change_with_text(
                    window,
                    cx,
                    &new_host,
                    &message,
                    &detail,
                    "Да, подключить агентов",
                    "Отмена",
                    move |_window, cx| apply_connect_agents(cx, &owned),
                );
            });
        }
    }
}

/// Название действия в отказах — ОДНО на все три места, где оно называется (отказ под операцией до вопроса, он же в момент
/// согласия, строка журнала): разойдись они, человек читал бы о трёх разных действиях там, где действие одно.
///
/// **Названо ДЕЙСТВИЕ, а не орган, и это не вкус** (находка 2 ревью круга 1). Первая редакция ставила сюда «„Подключить агентов“» —
/// в кавычках, подписью кнопки. Кнопки с такой подписью на экране нет: действие это делает полоз строки, а подписи у полоза нет
/// вовсе. Человек читал в журнале «повторите „Подключить агентов“» и шёл искать орган, которого не существует — то есть отказ,
/// заведённый, чтобы назвать причину, посылал по ложному следу.
///
/// Форма — та же, что у соседей по этому отказу («удаление», «смену режима», «смену публикации»): винительный падеж без кавычек.
/// Кавычки здесь и были признаком подписи органа.
pub(crate) const CONNECT_AGENTS: &str = "подключение агентов";

/// Записать новое текущее соединение, переустановить публикацию и перецикл
/// сеанса (`recycle_session`) — хвост `request_connect_agents`, вызванный
/// либо сразу, либо из согласия диалога. Отказ `save::connect_agents` (имя
/// исчезло между вопросом и ответом) — строка в журнал, дальше не идём:
/// нечего переключать.
///
/// **HIGH ревью круга починки 4 задачи 16.** `recycle_session` гасит и
/// поднимает сеанс, но публикации не касается — а httpd после переключения
/// продолжал бы публиковать ПРЕЖНЮЮ базу: сеанс новый, публикация ещё
/// старая, агент может получить данные не той базы, которую показывает
/// окно. Тем же путём, что `save_host` (`descriptor_changed` →
/// `republish_after_save` → `ensure_publication_now`), и своего второго
/// способа публиковать не заводим. Порядок — публикация РАНЬШЕ перецикла
/// сеанса, тот же, что в `save_host`: ребёнок моста пойдёт по
/// опубликованному адресу.
///
/// **Круг починки 5 задачи 16 — два ревьюера, одна находка.** Гашение
/// прежней публикации обязано смотреть на СТАРУЮ карточку: `ctx`, собранный
/// ПОСЛЕ `save::connect_agents`, несёт уже НОВУЮ (`ui.cfg` переписан), а
/// `stop_own_publication` проверяет `publication != "webserver"` у той
/// карточки, что лежит в `ctx.cfg.current()`. Старая auto (наш httpd),
/// новая webserver — старым кодом `stop_own_publication` решал бы «нечего
/// гасить» по НОВОЙ карточке, признак сбрасывался безусловно, и процесс
/// сиротел до перезагрузки машины. Снимок — `old_cfg`, целый `Cfg` до
/// записи (не только `Connection`: `Ctx` несёт `Cfg`, и его `.current()`
/// должен указывать на старую карточку по имени, которое мы покидаем).
///
/// Признак `LinkData::raised_publication` сбрасывается ТОЛЬКО по удаче
/// (`Ok(true)`) — на отказе (`Err`) или на «и так не наша публикация»
/// (`Ok(false)`, не должно случаться при согласованном признаке, но не
/// повод учить признак забывать) он остаётся как был, чтобы выключение и
/// выход могли повторить попытку, а не унести забытый процесс в бессрочное
/// сиротство.
///
/// Гонку результата публикации, пришедшего уже после переключения,
/// отдельно не лечим: предусловие (`mode_change_blocked` с
/// `LinkData::publishing.is_some()`, ruling а) не даёт переключиться, пока
/// публикация идёт — значит поздний результат может прийти только от
/// публикации, начатой уже ПОСЛЕ переключения, и это законный случай, не
/// гонка.
///
/// Что делать в момент ПРИМЕНЕНИЯ подключения — отдельно от решения
/// `request_connect_agents` (которое смотрит на предусловие ДО вопроса, а
/// вопрос нужен не всегда). Диалог не отнимает у окна фокус (та же спека, на
/// которой стоит `panel::delete_on_confirm`), и между вопросом и «Да,
/// подключить агентов» человек успевает запустить проверку, операцию или
/// публикацию — предусловие обязано быть пересчитано ЗАНОВО здесь, в момент
/// согласия, а не взято из того, что было верно до вопроса (отложенная
/// мелочь этой задачи, тот же довод, что Important 1 ревью круга починки 1
/// нашло у удаления карточки).
///
/// Тип, а не `bool`, тем же приёмом, что `DeleteOnConfirm`: запись
/// (`write_connect_agents`) требует имя карточки, и это имя лежит ИМЕННО в
/// варианте `Proceed`, а не рядом, в параметре функции-обёртки — тем же
/// грузом, каким `DeleteOnConfirm::Proceed` несёт `stop_session_first`. Без
/// этого груза «запись недостижима до `Proceed`» было бы утверждением
/// докстроки, которое ничего не доказывает: `apply_connect_agents` могла бы
/// игнорировать исход и писать по своему же параметру `name` прямо из ветки
/// `Blocked` — компилятор не возразил бы (круг починки 1 задачи 7,
/// Minor 2).
#[derive(Debug, PartialEq, Eq)]
enum ConnectAgentsStep {
    /// Отказ словами — ни запись, ни перецикл сеанса не идут, `current`
    /// остаётся прежним.
    Blocked(String),
    /// Можно писать — имя карточки, на которую переключаемся, тем же
    /// именем, что спросили на входе (`connect_agents_decision`
    /// самой не вольно его придумать — оно только повторяет то, что дали).
    Proceed(String),
}

/// **Пересчитываются ОБА предусловия, а не одно** (мелочь 2 ревью круга 1 задачи 5). Прежде здесь спрашивалась только идущая
/// работа, и асимметрия стояла без довода: карточка за время диалога тоже успевает опустеть — файл правят руками, а `adopt_cfg`
/// перечитывает его фоном, — и подключение к пустой карточке прошло бы ровно там, где его отдельно запретили. Что спросили до
/// вопроса, то спрашивается и в момент согласия; мера заполненности та же одна на продукт (`need::said`).
///
/// Карточки может не быть в списке вовсе (её удалили руками, пока висел вопрос) — тогда `None`, и это НЕ отказ: имя обязан
/// отвергнуть писатель своими словами (`save::connect_agents`), и перехватывать его отказ здесь значило бы завести второй.
fn connect_agents_decision(d: &LinkData, card: Option<&Connection>, name: &str) -> ConnectAgentsStep {
    if mode_change_blocked(d) {
        // Те же слова, что у отказа ДО вопроса (`request_connect_agents`,
        // исход `Blocked`) — находка начала этой же задачи: один
        // повод молчать об одном и том же двумя разными фразами незачем.
        return ConnectAgentsStep::Blocked(busy_refusal(d, CONNECT_AGENTS));
    }
    match card.and_then(|c| crate::need::said(crate::need::Deed::Serve, c)) {
        Some(why) => ConnectAgentsStep::Blocked(why),
        None => ConnectAgentsStep::Proceed(name.to_string()),
    }
}

/// Запись и решение «что делать с публикацией» вынесены в `write_connect_agents`
/// (берёт и возвращает только `Ui`, без `App`) — круг починки 5 задачи 16:
/// находку «`ctx` смотрит на новую карточку» без этого нельзя было бы
/// покрыть тестом вовсе (GPUI-гарнеса в дереве нет), а так под тестом —
/// именно тот `Ctx`, который эта функция передаст `stop_own_publication`.
fn apply_connect_agents(cx: &mut App, name: &str) {
    // Отказ (`Blocked`) кончается здесь же, в своей ветке — записи
    // (`write_connect_agents`) и перецикла сеанса в ней синтаксически нет:
    // их видно только внутри `Proceed`, и имя, которым она пишет, приходит
    // ИЗ НЕГО, а не из параметра этой функции — последний только донёс его
    // до решения, второй раз его в записи не читают.
    let card = cx.global::<Ui>().cfg.by_name(name).cloned();
    let name = match connect_agents_decision(conn(cx), card.as_ref(), name) {
        ConnectAgentsStep::Blocked(why) => {
            // Кадр просит сама строка — записи не случилось, и на экране больше
            // не переменилось ничего.
            note_line(cx, Line { kind: Kind::Fail, text: why });
            return;
        }
        ConnectAgentsStep::Proceed(name) => name,
    };
    let written = match write_connect_agents(cx, &name) {
        Ok(w) => w,
        Err(e) => {
            // То же, что у отказа выше: кадр просит строка.
            note_line(cx, Line { kind: Kind::Fail, text: e });
            return;
        }
    };
    if written.what.stop_old {
        match crate::ops_host::stop_own_publication(&written.old_ctx) {
            // Кадра не просим: «подняли ли мы публикацию» на экране не живёт.
            Ok(true) => conn_update(cx, |d, _| d.raised_publication = false),
            Ok(false) => {} // признак и ctx разошлись бы — не трогаем его, разберётся следующая попытка
            Err(e) => {
                note_line(cx, Line { kind: Kind::Warn, text: format!("HTTP-сервис прежней базы не остановлен: {e:#}") });
            }
        }
    }
    if written.what.raise_new {
        ensure_publication_now(cx);
    }
    recycle_session(cx);
    // Каталог проекта — заново (Important 6 ревью всей ветки). `refresh_project`
    // висел только на щелчке по вкладке «Инструменты», а смена текущего
    // соединения приходит мимо вкладок — из меню значка. Окно, открытое на
    // «Инструментах», тут же называло в подписи соединение B и его папку, а
    // карточки под подписью (репозиторий, ветка, неотправленные коммиты)
    // оставались от A: уверяющая подпись сверху делает старые факты не
    // просто устаревшими, а убедительными.
    crate::gui::refresh_project(cx);
    // Кадра не просим: перецикл сеанса зовёт его сам (`stop_session`/
    // `start_session` пишут сеанс через `conn_update` с `cx.notify()`, а
    // `run_readiness` — вердикт), и ещё один приходит от счётчика живых проб
    // проекта (`refresh_project`). Кто в списке «текущий», отрисовка читает у
    // настроек заново на том же кадре.
}

/// Результат `write_connect_agents`: `Ctx`, с которым обязан быть позван
/// `stop_own_publication` (несёт СТАРЫЙ `Cfg` — снимок до записи, см. ниже),
/// и решение, что делать с публикацией (`publication_after_connect`).
struct ConnectAgentsWrite {
    old_ctx: crate::ops_host::Ctx,
    what: PublicationAfterConnect,
}

/// Переписать `current` (`save::connect_agents`) и решить, что делать с
/// публикацией — часть `apply_connect_agents`, которой GPUI не нужен вовсе:
/// берёт и правит только `Ui`. Выделена специально ради теста (круг починки
/// 5 задачи 16, находка двух ревьюеров): без неё «`old_ctx` несёт СТАРУЮ
/// карточку, не новую» было бы утверждением в докстроке, которое никто не
/// проверяет.
///
/// `old_cfg` — снимок ВСЕГО `Cfg`, не только прежнего `Connection`: `Ctx`
/// несёт `Cfg` целиком, и `stop_own_publication` читает `ctx.cfg.current()`
/// — так что снимок обязан указывать на старую карточку по имени, которое
/// мы сейчас покидаем, а не только нести её поля отдельно.
fn write_connect_agents(cx: &mut App, name: &str) -> Result<ConnectAgentsWrite, String> {
    let ui = cx.global::<Ui>();
    let was_enabled = ui.enabled.load(Ordering::Relaxed);
    let old_cfg = ui.cfg.clone();
    let old_host = old_cfg.current().clone();
    let raised_publication = conn(cx).raised_publication;
    connect_agents(cx, name)?;
    let ui = cx.global::<Ui>();
    let base_changed = descriptor_changed(ui.cfg.current(), &old_host);
    let what = publication_after_connect(base_changed, was_enabled, raised_publication);
    let old_ctx = super::quiet_ctx_with(ui, old_cfg);
    Ok(ConnectAgentsWrite { old_ctx, what })
}

/// Что сделать с публикацией после переключения текущего — чистое ядро
/// публикационной половины `apply_connect_agents` (HIGH ревью круга
/// починки 4 задачи 16), под тестом без гарнеса: сама обвязка
/// (`ops_host::stop_own_publication`, `ensure_publication_now`) трогает
/// диск и сеть, а решение «нужно ли» от них не зависит.
///
/// `stop_old` — гасить прежний свой httpd БЕЗУСЛОВНО, как только база
/// сменилась (`base_changed`), независимо от `was_enabled`: он публикует
/// адрес, которого больше нет у текущего соединения, и оставлять его
/// висеть значило бы, что состояние публикации рапортует «готово» про
/// прежний адрес. `raise_new` — тем же правилом, что `republish_after_save`
/// у `save_host`, но со `was_enabled` на месте «обслуживания» (ruling круга
/// 4: переустанавливаем публикацию только когда MCP включены).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PublicationAfterConnect {
    pub(crate) stop_old: bool,
    pub(crate) raise_new: bool,
}

fn publication_after_connect(base_changed: bool, was_enabled: bool, raised_publication: bool) -> PublicationAfterConnect {
    PublicationAfterConnect { stop_old: base_changed && raised_publication, raise_new: republish_after_save(base_changed, was_enabled) }
}

/// Сменить режим ТЕКУЩЕГО соединения — общая последовательность, которую
/// проходит смена режима из ЛЮБОГО места (Important 3 ревью круга починки 1
/// задачи 16): отказ под идущей операцией (`mode_change_blocked`), вопрос
/// при живом обслуживании тем же диалогом, что у «Сохранить»
/// (`save_needs_confirm`/`confirm_database_change`), запись и перецикл
/// сеанса (`apply_mode`). До этого круга её знал только трей, а
/// переключатель «Это соединение» в карточке писал `mode` точечно, в обход —
/// карточка меняла транспорт ТЕКУЩЕГО соединения, не трогая ни сеанс, ни
/// замок, ни значок.
///
/// Пункт меню «Режим работы», который раньше её звал, решением владельца
/// 1.11 убран вовсе («публикация — поле соединения, и пункт меню убран
/// вовсе»; тем же доводом раньше ушёл режим — переключатель в значке один на
/// машину, а соединений несколько) — единственный зовущий теперь карточка
/// окна (`panel::answer_card`), и тревного значка здесь больше нет вовсе.
///
/// `false` — смена не состоялась из-за идущей операции; карточка сообщает об
/// этом строкой в журнал.
pub(crate) fn request_current_mode_change(cx: &mut App, mode: &'static str) -> bool {
    if mode_change_blocked(conn(cx)) {
        return false;
    }
    let ui = cx.global::<Ui>();
    let current = ui.cfg.current().mode.clone();
    if mode == current {
        return true;
    }
    let mut host = ui.cfg.current().clone();
    host.mode = mode.into();
    // Спрашивать не о чем (или спросить негде — окна сейчас нет) — пишем
    // сразу.
    let hidden = ui.window.is_none();
    if !save_needs_confirm(cx.global::<Ui>(), conn(cx), &host) || hidden {
        apply_mode(cx, mode);
        return true;
    }
    window::show_window(cx);
    let Some(w) = cx.global::<Ui>().window else { return true };
    let _ = w.update(cx, |_, window, cx| {
        confirm_database_change(window, cx, &host, move |_window, cx| apply_mode(cx, mode));
    });
    true
}

/// Сменить публикацию ТЕКУЩЕГО соединения — та же общая последовательность и в
/// том же порядке, что у `request_current_mode_change` (задача 5 плана
/// «Карточка публикации и удаление»): отказ под идущей операцией
/// (`mode_change_blocked` — ОДИН счёт на все двери, а не свой у каждой), вопрос
/// при живом обслуживании тем же диалогом, что у «Сохранить»
/// (`save_needs_confirm`/`confirm_database_change`), запись и перецикл сеанса
/// (`apply_publication`).
///
/// **Почему у текущей карточки не точечная запись.** Публикация — такая же
/// ось, как режим: уходя в «публикует платформа 1С», мы гасим СВОЙ httpd и
/// убираем свой дескриптор, а это действие над живой базой, не намерение в
/// файле. Точечная запись (`save::set_publication`) оставила бы свой httpd
/// висеть на адресе, которого у соединения больше нет.
///
/// Своей второй копии уборки публикации здесь нет: её делает
/// `apply_publication` — и делает ПОСЛЕ согласия человека (ответил «нет» на
/// вопрос о смене базы — ничего не тронуто).
///
/// `false` — смена не состоялась из-за идущей операции; вызывающий решает, как
/// об этом сказать (карточка — строкой в журнал словами `busy_now_word`).
pub(crate) fn request_current_publication_change(cx: &mut App, publication: &'static str) -> bool {
    if mode_change_blocked(conn(cx)) {
        return false;
    }
    let ui = cx.global::<Ui>();
    let current = ui.cfg.current().publication.clone();
    if publication == current {
        return true;
    }
    let mut host = ui.cfg.current().clone();
    host.publication = publication.into();
    // Спрашивать не о чем (или спросить негде — окна сейчас нет) — пишем
    // сразу, тем же приёмом, что у режима выше.
    let hidden = ui.window.is_none();
    if !save_needs_confirm(cx.global::<Ui>(), conn(cx), &host) || hidden {
        apply_publication(cx, publication);
        return true;
    }
    window::show_window(cx);
    let Some(w) = cx.global::<Ui>().window else { return true };
    let _ = w.update(cx, |_, window, cx| {
        confirm_database_change(window, cx, &host, move |_window, cx| apply_publication(cx, publication));
    });
    true
}

/// Что ложится в файл, когда `save_host` отказал на смене публикации
/// (Important 1 круга починки 1 задачи 5): публикация — всегда, а при снятом
/// нами адресе ещё и пустой `base_url`, ОДНОЙ записью (`save::save_tray_keys`).
///
/// **Почему пара, а не один ключ.** Выведенный от каталога базы адрес снимается
/// в памяти (см. `apply_publication`), и если на диск ушла бы только
/// публикация, файл остался бы с «webserver» и нашей же догадкой в `base_url`:
/// замок про неё молчит (поле непустое — `Cfg::publication_address_missing`),
/// `Cfg::base_url()` отдаёт догадку, и проба уходит на ЧУЖОЙ веб-сервер на 80.
/// Окно при следующем показе перечитывает файл и возвращает догадку в память —
/// то есть уборка в памяти без этой пары не держалась бы и минуты.
///
/// Решение вынесено в чистую функцию, чтобы держать его под тестом: саму
/// `apply_publication` без живого `App` не позвать (под тестом —
/// `a_refused_save_writes_the_publication_together_with_the_dropped_address`).
fn unsaved_publication_keys(publication: &'static str, dropped_address: bool) -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![("publication", publication)];
    if dropped_address {
        keys.push(("base_url", ""));
    }
    keys
}

/// Строка журнала, когда режим переключён, но в файл не записан. Применить
/// его мы вправе: это намерение человека, а не действие над базой —
/// публикацию здесь никто не поднимает, и связь при этом выключена. А вот
/// записать получается не всегда: `save_host` пишет весь файл и проверяет
/// его целиком (одна запись, один сторож — второго пути в toml не заводим).
///
/// **Слова говорят «не записаны», а не «не заполнены»** (правка 23.11):
/// полноту запись больше не судит вовсе (решение владельца, довод у
/// `cfg::Connection::validate`), и отказать `save_host` может только за
/// негодное значение, парный запрет списка или беду с диском — «допишите
/// поля» на любую из этих причин было бы советом не по адресу. Что именно
/// не так, говорит сам отказ, он приписан хвостом.
///
/// Поэтому `Warn`, а не `Fail`: сделано не всё, но сделано. И сказано, что
/// осталось, — иначе человек узнает о потере режима только после
/// перезапуска.
fn unsaved_switch_line(what: &str, label: &str, why: String) -> Line {
    Line {
        kind: Kind::Warn, text: format!("{what}: {label}. В файл это не записано — поправьте параметры и нажмите «Сохранить»: {why}")
    }
}

/// Записать, кто публикует базу, и поднять сеанс заново — та же форма, что у
/// `apply_mode`, и по той же причине: `save_host` берёт режим публикации из
/// текущих параметров, поэтому правится он здесь, после согласия человека.
///
/// Свой httpd и свой дескриптор к этому моменту уже убраны
/// (`ops_host::leave_own_publication` в обработчике): уборка идёт ДО записи,
/// иначе она увидела бы в параметрах «публикует веб-сервер» и вышла бы, не
/// тронув ничего.
///
/// **Открытая карточка перевязывается в конце — тем же
/// `sync_card_topology`, что у `apply_mode`** (Critical ревью всей ветки):
/// публикация — такая же ось состава полей карточки, как режим
/// (`panel::shown_fields`), и без перевязки карточка не отращивала «Адрес
/// публикации», хотя файл и `ui.cfg` уже были верны.
fn apply_publication(cx: &mut App, publication: &'static str) {
    // Имя — ДО записи, как в `apply_mode`, и из одного места: при отказе
    // текущее соединение не меняется, но брать его дважды по разным ветвям
    // match не за чем.
    let name = cx.global::<Ui>().cfg.current().name.clone();
    // Сняли ли мы выведенный нами адрес — нужно и ветви отказа ниже
    // (Important 1 круга починки 1: там это ВТОРОЙ ключ записи, иначе догадка
    // остаётся на диске), поэтому решение берётся здесь, до правки памяти, и
    // живёт одним признаком, а не считается заново по уже изменённому.
    let mut dropped_address = false;
    // Уходя в чужую публикацию, забираем своё: гасим свой httpd и убираем
    // свой дескриптор. **До** записи режима — после
    // неё уборка увидела бы «публикует веб-сервер» и не тронула бы ничего
    // (`leave_own_publication`), — и только здесь, после согласия человека:
    // ответил «нет» на вопрос о смене — ничего не тронуто.
    if publication == "webserver" {
        let ctx = super::ctx_for(cx.global::<Ui>());
        if let Err(e) = crate::ops_host::leave_own_publication(&ctx) {
            note_line(cx, Line { kind: Kind::Fail, text: format!("{e:#}") });
            return;
        }
        // Кадра не просим: «подняли ли мы публикацию» на экране не живёт, а
        // адрес строкой ниже — живёт, и за него просит `refresh_windows`
        // вызывающего (поле `cfg` ещё в глобале).
        conn_update(cx, |d, _| d.raised_publication = false);
        let ui = cx.global_mut::<Ui>();
        // Выведенный от каталога базы адрес в toml написали мы, а не человек
        // (`carried_base_url` в обычном режиме). Принять его за ответ нельзя:
        // в этом режиме он ничего не вписывал, а проба по нашей догадке ушла
        // бы на чужой веб-сервер. Снимаем — и замок окна честно скажет
        // «адрес не задан».
        if crate::cfg::is_derived_address(ui.cfg.current()) {
            ui.cfg.current_mut().base_url = String::new();
            dropped_address = true;
        }
    }
    cx.global_mut::<Ui>().cfg.current_mut().publication = publication.into();
    let host = cx.global::<Ui>().cfg.current().clone();
    match save_host(cx, host) {
        Ok(()) => {
            stop_session(cx);
            let mode = cx.global::<Ui>().cfg.current().mode.clone();
            let gate = conn(cx).gate.clone();
            if raise_session_after_mode_change(&mode, gate.as_deref()) {
                if let Err(e) = start_session(cx) {
                    note_line(cx, Line { kind: Kind::Fail, text: e });
                }
            }
            note_line(cx, Line { kind: Kind::Ok, text: format!("публикация: {}", link::publication_label(publication).to_lowercase()) });
        }
        Err(why) => {
            // Проверка всего файла не прошла — на свежем комплекте поля ещё
            // пусты. Для переключателя это не повод не сработать: он не
            // действие над базой, а намерение человека. Пишем свои ключи
            // (`save_tray_keys`), остальное в файле остаётся как было.
            //
            // Именно в файл, а не в память: окно перечитывает файл на каждом
            // показе, и намерение, оставленное в памяти, стирается первым же
            // открытием окна — поле «Адрес публикации» тогда не появляется
            // вовсе (находка владельца 28.10). Снятый адрес — ТОТ ЖЕ случай и
            // тот же довод (Important 1 круга починки 1), поэтому он идёт
            // второй половиной той же пары, а не остаётся только в памяти.
            let keys = unsaved_publication_keys(publication, dropped_address);
            if let Err(e) = save_tray_keys(cx.global_mut::<Ui>(), &keys) {
                note_line(cx, Line { kind: Kind::Fail, text: e });
                return;
            }
            note_line(cx, unsaved_switch_line("публикация базы", link::publication_label(publication), why));
            // Слова про снятый адрес — отдельной строкой, и только когда он
            // правда снят: человек обязан узнать, что в файле изменилось не
            // одно поле, и почему (адрес писали мы, а не он).
            if dropped_address {
                note_line(
                    cx,
                    Line {
                        kind: Kind::Warn,
                        text: "адрес публикации снят: прежний посчитала сама программа, а не вписали вы — впишите адрес, по которому \
                               база уже опубликована"
                            .into(),
                    },
                );
            }
            // И открываем то, что человеку осталось сделать: «Связь».
            // В режиме «публикует платформа 1С» там же появляется поле
            // «Адрес публикации», которое этот режим и требует, — иначе до
            // него было не добраться вовсе.
            view_change(cx, |v| v.set_tab(tab_for_unsaved_switch()));
            window::show_window(cx);
        }
    }
    // Обе ветви — и удачная запись, и `save_tray_key` — оставляют в `ui.cfg`
    // новую публикацию, значит и снимок открытой карточки обязан её увидеть
    // (см. докстроку). Тот же порядок, что у `apply_mode`: перевязка
    // последней — она же и зовёт кадр (`cx.notify()` панели), своего здесь
    // больше нет.
    super::panel::sync_card_topology(cx, &name);
}

/// Левый щелчок (отжатие кнопки) по значку — показать окно (открыть или
/// поднять уже открытое на передний план); закрывает окно только явное
/// действие человека в самом окне, не трей. Меню — только по правому, сюда
/// не попадает.
pub fn on_tray(ev: TrayIconEvent, cx: &mut App) {
    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
        window::show_window(cx);
    }
}

pub fn on_menu(ev: MenuEvent, cx: &mut App) {
    let Some(action) = menu_action(ev.id.0.as_str()) else { return };
    match action {
        MenuAction::Open => window::show_window(cx),
        MenuAction::Toggle => toggle_link(cx),
        MenuAction::Check => {
            window::show_window(cx);
            // Кадр за вкладку просит она сама (`set_tab` по ответу), и ветви
            // «идёт проверка» больше нечего добавить: прежде она звала
            // `refresh_windows` ровно ради этой строки.
            view_change(cx, |v| v.set_tab(Tab::Log));
            // Пока проверка (или установка) идёт, пункт меню только
            // показывает вкладку: второй прогон поверх первого путал бы
            // `busy` и писал бы отчёт дважды.
            if conn(cx).busy.is_none() {
                run_check(cx);
            }
        }
        // Независимая галочка, не радио-группа: нативный пункт уже
        // переключил сам себя, и `is_checked()` здесь читает то, что он
        // только что выставил, — тот же приём, что у
        // «Автозапуска»/«Автоподключения» ниже.
        //
        // `false` от `toggle_agent` теперь значит «щелчок не приняли вовсе»
        // (по этому агенту уже идёт работа), и только тогда галочку возвращаем
        // здесь же. Принятый щелчок уходит в свой поток, и его итог известен
        // позже (`Ev::Agent`) — галочку в согласие с файлом агента приводит
        // не этот код, а перестройка подменю по тому событию
        // (`Tray::set_agents`); возвращать её здесь было бы гаданием об итоге,
        // которого ещё нет.
        MenuAction::Agent(which) => {
            let ui = cx.global::<Ui>();
            let Some(i) = editors::AGENTS.iter().position(|d| d.id == which) else { return };
            let Some(on) = ui.tray.as_ref().map(|t| t.agents[i].is_checked()) else { return };
            if !toggle_agent(cx, i, on) {
                if let Some(t) = &cx.global::<Ui>().tray {
                    t.agents[i].set_checked(!on);
                }
            }
        }
        MenuAction::Theme(c) => {
            let kit = cx.global::<Ui>().kit.clone();
            if let Err(e) = c.store(&kit) {
                note_line(cx, Line { kind: Kind::Fail, text: format!("{e:#}") });
            }
            theme::apply(c, cx);
            if let Some(tray) = &cx.global::<Ui>().tray {
                tray.set_theme(c);
            }
        }
        MenuAction::Autostart => {
            let ui = cx.global::<Ui>();
            let Some(on) = ui.tray.as_ref().map(|t| t.autostart.is_checked()) else { return };
            if let Err(e) = crate::autostart::set(on) {
                if let Some(t) = &cx.global::<Ui>().tray {
                    t.autostart.set_checked(!on);
                }
                note_line(cx, Line { kind: Kind::Fail, text: format!("автозапуск: {e:#}") });
            }
        }
        MenuAction::Autoconnect => {
            let ui = cx.global::<Ui>();
            let Some(on) = ui.tray.as_ref().map(|t| t.autoconnect.is_checked()) else { return };
            let kit = ui.kit.clone();
            if let Err(e) = kit.state_set("autoconnect", if on { "1" } else { "0" }) {
                if let Some(t) = &cx.global::<Ui>().tray {
                    t.autoconnect.set_checked(!on);
                }
                note_line(cx, Line { kind: Kind::Fail, text: format!("автоподключение: {e:#}") });
            }
        }
        MenuAction::Quit => quit(cx),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        agent_available, agent_checked, agent_menu_id, busy_now_word, busy_refusal, connect_agents_decision, connect_agents_outcome,
        host_for_mode_change, icon_rgba, knock_tooltip, knocking_now, menu_action, mode_change_blocked, publication_after_connect,
        raise_session_after_mode_change, save_host, session_back_refusal, should_raise_session, toggle_enabled, unsaved_publication_keys,
        unsaved_switch_line, write_connect_agents, write_mode, ConnectAgentsOutcome, ConnectAgentsStep, Kind, MenuAction, ModeWrite,
        PublicationAfterConnect, TrayState, Ui, AGENTS_SUBMENU, CONNECT_AGENTS,
    };
    use crate::cfg::Connection;
    use crate::editors;
    use crate::gui::theme;
    use crate::gui::{conn, conn_of, LinkData};
    use crate::gui::{Busy, Running, Which, TRAY_PNG};
    use common::Phase;
    use std::time::Instant;

    #[test]
    fn menu_ids_map_to_actions_and_unknown_ids_to_nothing() {
        assert_eq!(menu_action("toggle"), Some(MenuAction::Toggle));
        assert_eq!(menu_action("quit"), Some(MenuAction::Quit));
        assert_eq!(menu_action("theme:dark"), Some(MenuAction::Theme(theme::Choice::Dark)));
        assert_eq!(menu_action("theme:system"), Some(MenuAction::Theme(theme::Choice::System)));
        assert_eq!(menu_action("autostart"), Some(MenuAction::Autostart));
        assert_eq!(menu_action("autoconnect"), Some(MenuAction::Autoconnect));
        assert_eq!(menu_action("nope"), None);
    }

    /// Решение владельца 1.11: публикация — поле соединения, режим — тоже
    /// (тем же доводом раньше ушёл он), и пункт меню убран вовсе — проверяем,
    /// что `menu_action` больше не узнаёт id этих пунктов.
    #[test]
    fn the_tray_knows_nothing_about_mode_and_publication_items_any_more() {
        assert_eq!(menu_action("mode:tunnel"), None);
        assert_eq!(menu_action("mode:local"), None);
        assert_eq!(menu_action("publication:auto"), None);
        assert_eq!(menu_action("publication:webserver"), None);
    }

    #[test]
    fn a_switch_that_could_not_be_saved_still_happened() {
        // Режим публикации — намерение человека, а не действие над базой:
        // публикацию здесь никто не поднимает. Поэтому он применяется, даже
        // когда записать его в файл не удалось, а человек читает, что
        // осталось сделать (находка владельца 28.10: «ничего не происходит»
        // на комплекте, где поля ещё не заполнены).
        //
        // Причина отказа — негодное ЗНАЧЕНИЕ, не пустое поле: с 23.11 запись
        // полноту не судит, и прежнее «Параметры заполнены не до конца»
        // советовало бы дописать поля там, где дописывать нечего.
        let l = unsaved_switch_line(
            "публикация базы",
            "Публикует платформа 1С",
            "соединение «Ромашка»: вид конфигурации базы не распознан — «бухгалтерия»".into(),
        );
        assert_eq!(l.kind, Kind::Warn);
        assert_eq!(
            l.text,
            "публикация базы: Публикует платформа 1С. В файл это не записано — поправьте параметры и нажмите «Сохранить»: соединение «Ромашка»: вид конфигурации базы не распознан — «бухгалтерия»"
        );
        // Та же строка служит и режиму работы: дыра у них общая.
        let m = unsaved_switch_line("режим работы", "Локально", "соединение «Ромашка»: в пути к базе есть «..»".into());
        assert!(m.text.starts_with("режим работы: Локально. В файл это не записано"), "{}", m.text);
    }

    /// Окно отказывает на пути с `..` и НИЧЕГО не пишет. Своей проверки у окна для
    /// этого нет и не нужно: «Сохранить» зовёт `cfg.validate()` (`save_host`), и
    /// правило живёт в одном месте (`cfg::has_parent_component`). Тест стоит здесь
    /// именно потому, что это свойство структурное: вынеси кто-нибудь `validate()` из
    /// `save_host` — и окно начнёт молча писать путь, который обходит защиту «папка
    /// принадлежит одному соединению». Проверено обратным ходом: со снятой проверкой
    /// в `cfg.rs` этот тест падает.
    #[test]
    fn the_window_refuses_a_folder_with_a_parent_component_and_writes_nothing() {
        crate::gui::in_app(|cx| {
            let ui = cx.global::<Ui>();
            let before = std::fs::read_to_string(ui.kit.state_path(crate::cfg::FILE)).unwrap_or_default();
            let mut host = ui.cfg.current().clone();
            host.project = r"C:\work\Buh\..\Buh2".into();
            let e = save_host(cx, host).unwrap_err();
            assert!(e.contains(".."), "{e}");
            assert_eq!(
                std::fs::read_to_string(cx.global::<Ui>().kit.state_path(crate::cfg::FILE)).unwrap_or_default(),
                before,
                "отказ не должен ничего записывать"
            );
        });
    }

    #[test]
    fn choosing_a_mode_writes_the_toml_and_restarts_the_session() {
        // Гоняется запись параметров, с которой `stop_session`/`start_session`
        // потом сверяются (режим живёт в настройках, а не в отдельном
        // состоянии), — ровно то, что обещает имя. Прежняя оговорка «у GPUI тут
        // нет оснастки без экрана» снята: живое приложение пробы появилось
        // вместе с переездом журнала в сущность (`gui::in_app`).
        crate::gui::in_app(|cx| {
            let ui = cx.global_mut::<Ui>();
            assert_eq!(ui.cfg.current().mode, "tunnel");
            ui.cfg.current_mut().mode = "local".into();
            let host = ui.cfg.current().clone();
            save_host(cx, host).unwrap();
            let ui = cx.global::<Ui>();
            assert_eq!(ui.cfg.current().mode, "local");
            let text = std::fs::read_to_string(ui.kit.state_path(crate::cfg::FILE)).unwrap();
            assert!(text.contains("mode = \"local\""), "{text}");
        });
    }

    #[test]
    fn tray_icon_is_the_badged_png() {
        let base = image::load_from_memory(TRAY_PNG).unwrap().to_rgba8();
        assert_eq!(icon_rgba(TrayState::Up).len(), (base.width() * base.height() * 4) as usize);
    }

    #[test]
    fn mode_switch_is_blocked_while_an_operation_or_a_check_runs() {
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        assert!(!mode_change_blocked(&d), "в покое ничего не мешает");
        d.busy = Some(Busy::Project);
        assert!(mode_change_blocked(&d), "идёт экспорт/импорт");
        d.busy = None;
        assert!(!mode_change_blocked(&d));
        // Повторная находка ревью: тест никогда не заводил `d.progress` —
        // без этого случая он прошёл бы и без ветки `progress.is_some()` в
        // `mode_change_blocked` (т.е. не поймал бы её удаление).
        let now = Instant::now();
        d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false });
        assert!(mode_change_blocked(&d), "идёт операция с карточкой хода");
        d.progress = None;
        assert!(!mode_change_blocked(&d));
        // Круг починки 5 задачи 16, ruling а: идущая публикация — тот же
        // счёт, одна дверь на смену режима и на переключение текущего
        // (`request_current_mode_change`, `request_connect_agents`), а не
        // два похожих. Без этой ветки тест прошёл бы и до правки — находка
        // ровно в её отсутствии.
        d.publishing = Some(now);
        assert!(mode_change_blocked(&d), "идёт публикация — дёргать текущее соединение нельзя");
        d.publishing = None;
        assert!(!mode_change_blocked(&d));
    }

    /// Important 1 круга починки 1 задачи 5 — мина в ветви ОТКАЗА `save_host`.
    /// В файл там ложится намерение человека, и при уходе в «публикует
    /// платформа 1С» со снятым адресом это ПАРА ключей: до правки писалась одна
    /// публикация, а выведенный нами адрес снимался только в памяти — на диске
    /// оставалась «webserver» и наша же догадка, замок про неё молчал (поле
    /// непустое), `Cfg::base_url()` отдавал догадку, и проба уходила на ЧУЖОЙ
    /// веб-сервер на 80; окно при следующем показе возвращало догадку и в
    /// память.
    ///
    /// Решение «что писать» вынесено в чистую функцию ровно затем, чтобы
    /// держать его под тестом: саму `apply_publication` без живого `App` не
    /// позвать. Вторую половину — что пара ложится ОДНОЙ записью и что в файле
    /// не остаётся догадки — держит
    /// `save::tests::the_tray_writer_puts_a_pair_of_keys_in_one_pass`.
    #[test]
    fn a_refused_save_writes_the_publication_together_with_the_dropped_address() {
        assert_eq!(unsaved_publication_keys("webserver", true), vec![("publication", "webserver"), ("base_url", "")]);
        // Адрес человека не снимали — и писать его нечего, в файле он свой.
        assert_eq!(unsaved_publication_keys("webserver", false), vec![("publication", "webserver")]);
        // Обратно в «публикует коннектор» адрес считает сама программа.
        assert_eq!(unsaved_publication_keys("auto", false), vec![("publication", "auto")]);
    }

    /// Задача 5 плана «Карточка публикации и удаление»: смена публикации у
    /// ТЕКУЩЕЙ карточки идёт той же дверью, что смена режима
    /// (`request_current_publication_change` → `mode_change_blocked`), и
    /// ВТОРОГО счёта занятости у неё нет — иначе два похожих счёта однажды
    /// разошлись бы, и переключатель карточки дёрнул бы текущее соединение
    /// посреди публикации (результат, пришедший уже после переключения, лёг бы
    /// на прежнюю базу).
    ///
    /// Чего этот тест НЕ проверяет, прямо (Minor 1 круга починки 1, и оттуда
    /// же имя теста — прежнее обещало покрытие самой последовательности):
    /// `request_current_publication_change` здесь не зовётся и позвана быть не
    /// может — без живого `App` её не вызвать, гарнеса `gpui::test` в этом
    /// ящике нет вовсе (`gpui` приходит транзитивно, с `gpui-kit`), и по той же
    /// причине своего теста нет и у `request_current_mode_change`. Под тестом
    /// стоит СЧЁТ у двери публикации и слово отказа — не то, что дверь его
    /// спрашивает.
    #[test]
    fn the_publication_door_counts_busy_with_the_same_single_count_and_word() {
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        assert!(!mode_change_blocked(&d), "в покое ничего не мешает");
        d.publishing = Some(Instant::now());
        assert!(mode_change_blocked(&d), "идёт публикация — смена публикации текущей карточки не состоится");
        // И отказ назовёт, что именно идёт, а не «операцию» вообще: то же
        // слово берёт карточка (`panel::answer_card`), что и отказ
        // подключить агентов.
        assert_eq!(busy_now_word(&d), "публикация базы");
        d.publishing = None;
        d.busy = Some(Busy::Project);
        assert!(mode_change_blocked(&d), "идёт проверка — тот же счёт, не второй");
    }

    /// Пункт трея и переключатель окна запираются одним замком и расходиться
    /// не могут: у трея нет своего мнения о готовности.
    #[test]
    fn the_tray_item_follows_the_same_gate() {
        use crate::gui::panel::switch_locked;
        for on in [false, true] {
            for gate in [None, Some("не задан пользователь базы")] {
                assert_eq!(
                    toggle_enabled(gate.is_some(), on),
                    !switch_locked(gate, on, false),
                    "трей и окно разошлись: on={on}, gate={gate:?}"
                );
            }
        }
        // Что именно это значит: заперто — не включить; уже включено —
        // выключить можно всегда.
        assert!(!toggle_enabled(true, false));
        assert!(toggle_enabled(true, true));
        assert!(toggle_enabled(false, false));
    }

    /// Значок идёт тем же порядком разрешения, что и точка в карточке.
    /// Проверяется боевой путь — `tray_state_now`, то самое, что зовёт
    /// `sync_tray`: прежний тест звал `tray_state_of` напрямую и оставался
    /// зелёным, пока значок считался старым правилом (находка ревью).
    #[test]
    fn the_tray_follows_the_card_order() {
        use crate::gui::tray_state_now;
        use crate::gui::Verdict;
        use crate::session::State;
        use common::check::Check;

        let now = Instant::now();
        let mut ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        #[allow(unused_mut)]
        let mut en = crate::gui::EnrollmentData::default();
        ui.cfg.current_mut().mode = "local".into();
        d.link = State::Up { since: now };
        // `Ui::for_test` считает замок по каталогу теста, и там он заперт
        // (ни инструментов, ни платформы) — а речь здесь про цвет значка при
        // открытом замке; запертый проверяется ниже отдельно.
        d.gate = None;
        let fail = Verdict::NotReady(Check::fail("проект", "не разложен", "1c-connect install"));

        // Вердикт — параметром: он уехал в сущность готовности, а
        // `tray_state_now` функция читающая, и приложения GPUI ей не нужно
        // (закон фазы).
        assert_eq!(tray_state_now(&ui, &d, &en, &Verdict::Ready, now), TrayState::Up, "всё сошлось — зелёный");
        // Вердикт провален — своё состояние, и зелёным оно не бывает.
        assert_eq!(tray_state_now(&ui, &d, &en, &fail, now), TrayState::Warn);
        // Вердикт ещё не посчитан — «занято», не зелёный.
        assert_eq!(tray_state_now(&ui, &d, &en, &Verdict::Checking, now), TrayState::Busy);
        // Идёт операция — побеждает она, даже поверх провалившегося вердикта.
        d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false });
        assert_eq!(tray_state_now(&ui, &d, &en, &fail, now), TrayState::Busy);
        d.progress = None;
        // Идёт проверка — карточки хода у неё нет, но значку это занятость.
        d.busy = Some(Busy::Check);
        assert_eq!(tray_state_now(&ui, &d, &en, &fail, now), TrayState::Busy);
        d.busy = None;
        // Замок и выключенное обслуживание — серый.
        d.gate = Some("не задан пользователь базы".into());
        assert_eq!(tray_state_now(&ui, &d, &en, &Verdict::Ready, now), TrayState::Off);
        d.gate = None;
        d.link = State::Off;
        assert_eq!(tray_state_now(&ui, &d, &en, &Verdict::Ready, now), TrayState::Off);
    }

    /// Задача 7 работы 7.12: при свёрнутом в трей окне стук агента уходил в
    /// тишину — значок единственный орган, который виден всегда. Шаг 1
    /// задания нашёл: сегодня значок про стук не знает вовсе, ни про
    /// партнёрский, ни про агентский (`panel::card` читает ТРАНСПОРТ, не
    /// `Enroll`) — значит мера одна на оба рода стука (`tray::anything_knocking`),
    /// не отдельная ради гостя.
    ///
    /// Ждёт агент → значок в состоянии «нужен человек»; ответили → вернулся
    /// в прежнее. И то же самое для ждущего ПАРТНЁРА: одна мера, две дороги
    /// к ней.
    #[test]
    fn a_knocking_agent_shows_on_the_tray() {
        use crate::enroll::{About, Request};
        use crate::gui::{tray_state_now, Pending, Verdict};
        use crate::session::State;
        use crate::wire::BaseFields;

        let now = Instant::now();
        let key = iroh::SecretKey::from_bytes(&[9; 32]).public();

        // Агент: карточка «всё на одной машине», обслуживание включено, вопросов к готовности нет.
        let mut ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        #[allow(unused_mut)]
        let mut en = crate::gui::EnrollmentData::default();
        ui.cfg.current_mut().mode = "local".into();
        ui.cfg.current_mut().role = "accept".into();
        d.link = State::Up { since: now };
        d.gate = None;
        // Вердикт — параметром: он живёт в сущности готовности, а эта проба
        // про стук, и своего приложения ей не нужно.
        let ready = Verdict::Ready;
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Up, "пока не стучали — обычный зелёный");

        let (tx, _rx) = tokio::sync::oneshot::channel();
        en.waiting.take(Pending::new(Request { who: crate::enroll::Who::Peer(key), about: About::Guest }, tx));
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Warn, "ждёт агент — значок в состоянии «нужен человек»");

        en.waiting.lock().clear();
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Up, "ответили — вернулся в прежнее");

        // Партнёр: та же мера, другая дорога к ней — заявка К КАРТОЧКЕ, не к гостю.
        let mut ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        #[allow(unused_mut)]
        let mut en = crate::gui::EnrollmentData::default();
        ui.cfg.current_mut().mode = "tunnel".into();
        ui.cfg.current_mut().role = "accept".into();
        d.link = State::Up { since: now };
        d.gate = None;
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Up);

        let card = ui.cfg.current().clone();
        let (tx, _rx) = tokio::sync::oneshot::channel();
        let request = Request {
            who: crate::enroll::Who::Peer(key),
            about: About::Card {
                card: card.id().clone(),
                card_name: card.name.clone(),
                base: BaseFields { base_id: card.id().on_wire(), base_name: "Бухгалтерия".into(), write: true },
                says_name: "Заказчик".into(),
            },
        };
        en.waiting.take(Pending::new(request, tx));
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Warn, "ждёт партнёр — та же мера, что у агента");
        en.waiting.lock().clear();
        assert_eq!(tray_state_now(&ui, &d, &en, &ready, now), TrayState::Up, "ответили — вернулся в прежнее");
    }

    /// Круг правок 1, Important ревью: «Проверить» ставит `d.busy` БЕЗ карточки хода (`d.progress`) — значок
    /// (`tray_state_now`) гасит занятость РАНЬШЕ именно этим признаком, а старая `knocking_now` спрашивала только
    /// `d.progress.is_none()`. Значок уже говорил «Проверяю…» (жёлтый), а подсказка (`sync_tray`, минуя занятость
    /// значка) успевала отдать слова стука — два органа одного окна говорили разное одновременно.
    #[test]
    fn a_check_in_progress_and_a_knock_do_not_split_the_icon_from_the_tooltip() {
        use crate::enroll::{About, Request};
        use crate::gui::{tray_state_now, Pending, Verdict};
        use crate::session::State;

        let now = Instant::now();
        let key = iroh::SecretKey::from_bytes(&[11; 32]).public();

        let mut ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        #[allow(unused_mut)]
        let mut en = crate::gui::EnrollmentData::default();
        ui.cfg.current_mut().mode = "local".into();
        ui.cfg.current_mut().role = "accept".into();
        d.link = State::Up { since: now };
        d.gate = None;

        let (tx, _rx) = tokio::sync::oneshot::channel();
        en.waiting.take(Pending::new(Request { who: crate::enroll::Who::Peer(key), about: About::Guest }, tx));

        // Идёт проверка — карточки хода у неё нет, но значку (и подсказке) это та же занятость.
        d.busy = Some(Busy::Check);
        assert_eq!(tray_state_now(&ui, &d, &en, &Verdict::Ready, now), TrayState::Busy, "занятость побеждает даже поверх стука");
        assert!(
            !knocking_now(&ui, &d, &en),
            "подсказка обязана увидеть ту же занятость, что и значок — иначе она отдаст слова стука поверх жёлтого «Проверяю…»"
        );
    }

    /// Шаг 3 задания: подсказка значка называет ПРЕДМЕТ стука человеческими
    /// словами — чего просят и где отвечать, — а не детали протокола: без
    /// латиницы, без имени чужого продукта, без отпечатка целиком (закон
    /// окна 6). Проверяется словами ПОСЛЕ имени программы: «1c-connect» —
    /// имя этой самой программы, а не чужое, и значок называл его в подсказке
    /// всегда, задолго до этой задачи.
    #[test]
    fn the_tray_tooltip_names_the_knock_in_plain_words() {
        let text = knock_tooltip();
        let words = text.strip_prefix("1c-connect: ").unwrap_or(&text);
        assert!(words.contains("ждёт разрешения"), "называет, чего просят: {text}");
        assert!(words.contains("окно"), "называет, где отвечать: {text}");
        assert!(!words.chars().any(|c| c.is_ascii_alphabetic()), "без латиницы и без имени чужого продукта: {text}");
    }

    /// Смена режима не поднимает сеанс поверх погашенного обслуживания:
    /// туннель, поднятый при запертом замке, показал бы зелёное «Подключён»,
    /// пока мост отказывает каждому вызову (находка S5). Локальные слушатели
    /// при этом поднимаются всегда — они держат порты и несут агенту причину
    /// отказа, а не «соединение отклонено».
    #[test]
    fn a_locked_gate_keeps_the_tunnel_down_after_a_mode_change() {
        let why = Some("не задан пользователь базы");
        assert!(!raise_session_after_mode_change("tunnel", why), "туннель поверх запертого замка");
        assert!(raise_session_after_mode_change("tunnel", None));
        assert!(raise_session_after_mode_change("local", why), "порты в локальном режиме подняты всегда");
        assert!(raise_session_after_mode_change("local", None));
    }

    /// Critical ревью круга починки 2 задачи 16: три исхода нажатия
    /// подключения агентов, чистое ядро `request_connect_agents` — заблокировано
    /// операцией, нужен вопрос (то же основание, что у «Сохранить»), или
    /// применяем сразу. Коротышки «параметры совпали — пропустить» здесь НЕТ
    /// нарочно: у этой функции только два параметра, и сравнивать режимы
    /// негде — находка ревью была ровно в том, что переключение (в отличие
    /// от смены режима) не имеет права на такой короткий путь вовсе.
    #[test]
    fn connect_agents_outcome_blocks_first_then_asks_and_otherwise_proceeds() {
        let needed = || Some("база — путь к информационной базе".to_string());
        assert_eq!(connect_agents_outcome(true, None, true), ConnectAgentsOutcome::Blocked, "идёт операция — вопрос не успевает");
        assert_eq!(connect_agents_outcome(true, None, false), ConnectAgentsOutcome::Blocked);
        assert_eq!(connect_agents_outcome(true, needed(), false), ConnectAgentsOutcome::Blocked, "идущая работа важнее пустых полей");
        assert_eq!(
            connect_agents_outcome(false, needed(), true),
            ConnectAgentsOutcome::Needed(needed().unwrap()),
            "пустой карточке подключение не предлагают МОЛЧА, и спрашивать про смену базы у неё нечего"
        );
        assert_eq!(connect_agents_outcome(false, None, true), ConnectAgentsOutcome::NeedsConfirm);
        assert_eq!(connect_agents_outcome(false, None, false), ConnectAgentsOutcome::Proceed);
    }

    /// Отложенная мелочь этой задачи: диалог подключения не отнимает
    /// фокус окна, и между вопросом (где предусловие уже проверено один раз,
    /// `connect_agents_outcome` выше) и согласием человек успевает запустить
    /// проверку — применение обязано переспросить предусловие ЗАНОВО, а не
    /// довериться более раннему ответу. `current` здесь не трогаем вовсе:
    /// `connect_agents_decision` читает `&Ui`, не `&mut Ui`, и у
    /// заблокированного исхода нет пути к записи — это видно из одной
    /// сигнатуры, без гарнеса GPUI. `Proceed` несёт то же имя, которое
    /// получила на входе (круг починки 1 задачи 7, Minor 2) — проверяю и
    /// это, а не только сам факт разрешения.
    #[test]
    fn connecting_agents_rechecks_both_preconditions_at_apply_time() {
        let ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        let current_before = ui.cfg.current.clone();
        assert!(!mode_change_blocked(&d), "в покое предусловие проходит — тест должен ловить именно занятость");

        d.busy = Some(Busy::Project);
        match connect_agents_decision(&d, None, "Ромашка") {
            ConnectAgentsStep::Blocked(why) => assert!(why.contains("проверка") && why.contains(CONNECT_AGENTS), "{why}"),
            ConnectAgentsStep::Proceed(_) => panic!("занятость обязана отказать, а не разрешить запись"),
        }
        assert_eq!(ui.cfg.current, current_before, "отказ не трогает текущее соединение");

        d.busy = None;
        assert_eq!(
            connect_agents_decision(&d, None, "Ромашка"),
            ConnectAgentsStep::Proceed("Ромашка".to_string()),
            "в покое запись разрешена, и несёт то же имя"
        );

        // **Вторая половина предусловия — та же, что до вопроса** (мелочь 2 ревью круга 1): карточка за время диалога успевает
        // опустеть (файл правят руками, `adopt_cfg` перечитывает его фоном), и подключение к пустой обязано отказать теми же
        // словами, какими отказало бы до вопроса.
        let mut empty = crate::cfg::Connection { name: "Ромашка".into(), ..Default::default() };
        empty.base_here = true;
        let why = crate::need::said(crate::need::Deed::Serve, &empty).expect("пустой карточке нечем работать");
        assert_eq!(
            connect_agents_decision(&d, Some(&empty), "Ромашка"),
            ConnectAgentsStep::Blocked(why),
            "мера заполненности одна на продукт, и в момент согласия спрашивается она же"
        );
        // А карточки нет в списке вовсе — не отказ этой функции: имя отвергнет писатель своими словами.
        assert_eq!(connect_agents_decision(&d, None, "Ромашка"), ConnectAgentsStep::Proceed("Ромашка".to_string()));
    }

    /// MEDIUM ревью круга починки 4 задачи 16: перецикл (`recycle_session`,
    /// общий для смены режима и переключения текущего) не поднимает сеанс,
    /// если обслуживание было выключено ДО переключения — выключенный
    /// переключатель не обходится ни одним из этих двух действий.
    #[test]
    fn should_raise_session_keeps_a_disabled_switch_off() {
        assert!(!should_raise_session(false, "tunnel", None), "MCP выключены — перецикл не включает их обратно");
        assert!(!should_raise_session(false, "local", None), "выключено значит выключено даже в локальном режиме");
        assert!(should_raise_session(true, "tunnel", None), "живой сеанс можно перезапустить");
        assert!(!should_raise_session(true, "tunnel", Some("замок")), "замок всё равно сильнее включённого выключателя");
    }

    /// Круг починки 1 задачи 12: что ДОЛЖНА вернуть `host_for_mode_change` на
    /// входе и выходе из «одна машина».
    ///
    /// **Этот тест не сторожит боевой путь (находка координатора, круг
    /// починки 2, Important 1).** `save_host` (`save.rs`) сама перетирает
    /// `host.base_here` значением из `ui.cfg.current().base_here` ДО того,
    /// как результат этой функции доходит до диска — так что вырезание `if
    /// mode == "local" { host.base_here = true; }` из `host_for_mode_change`
    /// этот тест честно ловит, но вырезание настоящей починки
    /// (`ui.cfg.current_mut().base_here = host.base_here;` в `write_mode`)
    /// он пропустит: `host_for_mode_change` она не трогает, и чистая
    /// функция как была, так и останется верной. Та находка — за
    /// `applying_local_mode_writes_base_here_in_cfg_and_on_disk` ниже, она
    /// гоняет `write_mode` целиком.
    #[test]
    fn entering_local_mode_pulls_base_here_along_in_the_same_record() {
        let stuck = Connection { base_here: false, mode: "tunnel".into(), ..Connection::default() };

        let host = host_for_mode_change(&stuck, "local");

        assert_eq!(host.mode, "local");
        assert!(host.base_here, "входя в «одна машина», база обязана стать здешней в той же карточке");

        // Уход из локального режима эту ось не трогает — это отдельный
        // переключатель («Где база»), а не часть ответа «Это соединение».
        let was_local = Connection { base_here: false, mode: "local".into(), ..Connection::default() };
        let left = host_for_mode_change(&was_local, "tunnel");
        assert_eq!(left.mode, "tunnel");
        assert!(!left.base_here, "выход из «одна машина» не меняет «где база» сам по себе");
    }

    /// Круг починки 2 задачи 12, Important 1 — тест, который действительно
    /// сторожит боевой путь. Владелец был на ТЕКУЩЕЙ карточке: её смена
    /// режима идёт `write_mode` (через `apply_mode`), не через
    /// `panel::answer_card` → `gui::set_keys` (та дверь — только
    /// для нетекущей). Падает, если вырезать
    /// `ui.cfg.current_mut().base_here = host.base_here;` из `write_mode`:
    /// без неё `save_host` (`save.rs`, перенос «того, чего форма не несёт»)
    /// перетрёт `host.base_here` ПРЕЖНИМ значением из `ui.cfg`, и файл
    /// получит `mode = "local"` при застрявшем `base_here = false` — ровно
    /// то, что увидел владелец.
    #[test]
    fn applying_local_mode_writes_base_here_in_cfg_and_on_disk() {
        crate::gui::in_app(|cx| {
            let ui = cx.global_mut::<Ui>();
            assert_eq!(ui.cfg.current().mode, "tunnel");
            ui.cfg.current_mut().base_here = false;

            let outcome = write_mode(cx, "local");

            assert!(matches!(outcome, ModeWrite::Saved), "фикстура валидна в локальном режиме — полная запись обязана пройти");
            let ui = cx.global::<Ui>();
            assert_eq!(ui.cfg.current().mode, "local");
            assert!(ui.cfg.current().base_here, "в памяти — обе оси");
            let text = std::fs::read_to_string(ui.kit.state_path(crate::cfg::FILE)).unwrap();
            assert!(text.contains("mode = \"local\""), "{text}");
            assert!(text.contains("base_here = true"), "{text}");
            assert!(!text.contains("base_here = false"), "{text}");
        });
    }

    /// Круг починки 2 задачи 12, Important 1 — та же пара, но на отказе
    /// `save_host`: запасной путь обязан писать `mode` и `base_here` ОДНОЙ
    /// записью (`save_tray_keys`), не одним `mode` (`save_tray_key`) — иначе
    /// половинчатая запись на отказе воспроизводит ту же находку владельца,
    /// просто на другой ветке.
    ///
    /// **Отказ здесь — за НЕГОДНОЕ ЗНАЧЕНИЕ, а не за пустое поле.** Прежде
    /// тест ронял `save_host` пустым `base_path` («свежий комплект»), но с
    /// 23.11 полнота записи не указ (решение владельца, довод у
    /// `cfg::Connection::validate`), и уронить запись пустотой больше нечем.
    /// Сцена вместо неё — файл, правленный руками: вид конфигурации базы
    /// назван словом, которого программа не знает. Запасной путь от причины
    /// отказа не зависит, и держит тест ровно его.
    #[test]
    fn applying_local_mode_on_a_failed_save_still_writes_the_pair_through_the_fallback() {
        crate::gui::in_app(|cx| {
            let ui = cx.global_mut::<Ui>();
            ui.cfg.current_mut().configuration = "бухгалтерия".into();
            ui.cfg.current_mut().base_here = false;

            let outcome = write_mode(cx, "local");

            let why = match outcome {
                ModeWrite::Unsaved(why) => why,
                other => panic!("ожидали Unsaved (save_host отказывает на негодном значении) — получили {other:?}"),
            };
            // Слова отказа — для ОКНА (их читает журнал): величина названа так, как она подписана на экране, а имя ключа
            // `configuration` остаётся читателю файла — его снимает `cfg::said_in_window` (задача 6 плана, её докстрока).
            assert!(why.contains("вид конфигурации базы не распознан"), "отказ называет величину словами человека: {why}");
            assert!(!why.contains("configuration"), "и не ключом toml: {why}");
            let ui = cx.global::<Ui>();
            assert_eq!(ui.cfg.current().mode, "local", "намерение в памяти — даже когда полная запись отказала");
            assert!(ui.cfg.current().base_here);
            let text = std::fs::read_to_string(ui.kit.state_path(crate::cfg::FILE)).unwrap();
            assert!(text.contains("mode = \"local\"") && text.contains("base_here = true"), "{text}");
        });
    }

    /// HIGH ревью круга починки 4 задачи 16: после переключения текущего
    /// публикация обязана переехать на новую базу, а чужой (нашей же, но
    /// прежней) больше не висеть — независимо от того, включено ли сейчас
    /// обслуживание (гасить прежний httpd нужно всегда, раз база сменилась;
    /// поднимать новую публикацию — только когда включено, тем же правилом,
    /// что у `save_host`/`republish_after_save`).
    #[test]
    fn publication_after_connect_stops_the_old_one_and_only_raises_the_new_when_enabled() {
        // База не изменилась — публикация прежней базы ещё в силе, трогать нечего.
        assert_eq!(publication_after_connect(false, true, true), PublicationAfterConnect { stop_old: false, raise_new: false });
        // База изменилась, свой httpd был поднят, MCP включены — гасим старый и поднимаем новый.
        assert_eq!(publication_after_connect(true, true, true), PublicationAfterConnect { stop_old: true, raise_new: true });
        // MCP выключены — новую публикацию не поднимаем, но прежний свой httpd всё равно гасим: он держит адрес, которого у текущего соединения больше нет.
        assert_eq!(publication_after_connect(true, false, true), PublicationAfterConnect { stop_old: true, raise_new: false });
        // Свой httpd не поднимали (публикует веб-сервер) — гасить нечего, но новую, если включено, всё равно переустанавливаем.
        assert_eq!(publication_after_connect(true, true, false), PublicationAfterConnect { stop_old: false, raise_new: true });
    }

    /// Круг починки 5 задачи 16 — находка двух ревьюеров одновременно, и
    /// ровно тот случай, который оба назвали: переключение со СТАРОЙ
    /// карточки `auto` (наш httpd поднят) на НОВУЮ `webserver`. Без снимка
    /// `old_cfg`, взятого ДО `save::connect_agents`, `old_ctx` нёс бы уже НОВУЮ
    /// карточку — `stop_own_publication` решил бы по ней «нечего гасить»
    /// (`Ok(false)`), и прежний процесс остался бы сиротой.
    ///
    /// Тест гоняет `write_connect_agents` — часть `apply_connect_agents`,
    /// которой `App` не нужен вовсе, выделенную специально ради этого
    /// теста, — и дальше ПРОВЕРЯЕТ не решение, а сам `Ctx`: зовёт
    /// `stop_own_publication(&written.old_ctx)` и требует, чтобы она НЕ
    /// сказала «нечего гасить». Если кто-нибудь однажды соберёт `old_ctx`
    /// из `ui.cfg` ПОСЛЕ записи (как было до этого круга) — тест упадёт
    /// именно на этой строке.
    #[test]
    fn write_connect_agents_builds_the_old_ctx_not_the_new_one() {
        crate::gui::in_app_with(
            |ui| {
                ui.cfg.current_mut().publication = "auto".into();
                ui.cfg.connections.push(Connection {
                    name: "Ромашка".into(),
                    base_path: "C:\\Bases\\Ромашка".into(),
                    project: "C:\\proj\\Ромашка".into(),
                    publication: "webserver".into(),
                    ..ui.cfg.current().clone()
                });
                crate::gui::with_params_file(ui);
            },
            |cx| {
                conn_of(cx, |d| d.raised_publication = true);
                let written = write_connect_agents(cx, "Ромашка").unwrap();

                assert!(written.what.stop_old, "старая карточка auto держала свой httpd — гасить обязаны");
                assert_ne!(
                    crate::ops_host::stop_own_publication(&written.old_ctx).ok(),
                    Some(false),
                    "old_ctx обязан нести СТАРУЮ карточку (auto) — Ok(false) означал бы, что он смотрит на новую (webserver)"
                );
            },
        );
    }

    /// Круг починки 5 задачи 16, ruling в: признак `raised_publication`
    /// сбрасывается ТОЛЬКО когда гашение решило, что оно и правда наше
    /// (`Ok(true)`) — `write_connect_agents` сама этого не делает (решение
    /// принимает вызывающий, `apply_connect_agents`, уже с реальным
    /// результатом `stop_own_publication`), и этот тест фиксирует именно
    /// это разделение: после переключения признак остаётся как был, пока
    /// никто не подтвердил удачу.
    #[test]
    fn write_connect_agents_itself_never_touches_the_flag() {
        crate::gui::in_app_with(
            |ui| {
                ui.cfg.current_mut().publication = "auto".into();
                ui.cfg.connections.push(Connection {
                    name: "Ромашка".into(),
                    base_path: "C:\\Bases\\Ромашка".into(),
                    project: "C:\\proj\\Ромашка".into(),
                    publication: "webserver".into(),
                    ..ui.cfg.current().clone()
                });
                crate::gui::with_params_file(ui);
            },
            |cx| {
                conn_of(cx, |d| d.raised_publication = true);
                write_connect_agents(cx, "Ромашка").unwrap();

                assert!(
                    conn(cx).raised_publication,
                    "решение, сбрасывать ли признак, принимает вызывающий по результату гашения, не эта функция"
                );
            },
        );
    }

    /// Круг починки 5 задачи 16, ruling а: отказ подключить агентов называет,
    /// что именно идёт, — операцию важнее проверки (у операции есть
    /// карточка хода), публикацию последней (её одну можно начать и без
    /// операции/проверки).
    #[test]
    fn busy_now_word_names_the_operation_the_check_or_the_publication() {
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        let now = Instant::now();
        d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false });
        assert_eq!(busy_now_word(&d), "операция");
        d.progress = None;
        d.busy = Some(Busy::Project);
        assert_eq!(busy_now_word(&d), "проверка");
        d.busy = None;
        d.publishing = Some(now);
        assert_eq!(busy_now_word(&d), "публикация базы");
    }

    /// Требование ревью всей ветки к отложенному: фраза «Сейчас идёт <что> —
    /// подождите её завершения и повторите <действие>» была написана в ПЯТИ
    /// местах (`panel::answer_card`, `panel::answer_card`,
    /// `save::delete_blocked_reason`, `connect_agents_decision`,
    /// проводка подключения агентов), и хвосты у них разошлись: у двоих стояло
    /// «повторите.» без названного действия, у удаления не было точки.
    /// Теперь источник один (`busy_refusal`), и различается только то, что
    /// повторить.
    ///
    /// Под тестом стоят ДВЕ двери из пяти — те, что достижимы без живого
    /// `App`: решение подключить агентов и отказ удаления. Три остальные
    /// (проводка карточки в `panel.rs`) зовут ту же `busy_refusal` прямо, а
    /// GPUI-гарнеса в дереве нет (тот же довод, что у соседних тестов этого
    /// файла).
    #[test]
    fn every_busy_door_speaks_one_phrase() {
        let ui = Ui::for_test();
        #[allow(unused_mut)]
        let mut d = LinkData::new(None);
        d.publishing = Some(Instant::now());
        // Хвост называет действие и кончается точкой — у ВСЕХ, какое бы
        // действие ни подставили.
        for retry in ["удаление", "смену режима", "смену публикации", CONNECT_AGENTS] {
            let said = busy_refusal(&d, retry);
            assert_eq!(said, format!("Сейчас идёт публикация базы — подождите её завершения и повторите {retry}."), "{said}");
        }
        // И обе достижимые двери берут фразу оттуда, а не пишут свою.
        assert_eq!(connect_agents_decision(&d, None, "Buh"), ConnectAgentsStep::Blocked(busy_refusal(&d, CONNECT_AGENTS)));
        assert_eq!(crate::gui::save::delete_blocked_reason(&ui, &d, "Buh"), Some(busy_refusal(&d, "удаление")));
    }

    /// Important 1 ревью всей ветки: удаление карточки гасит сеанс ДО записи,
    /// и на отказе записи его надо поднять обратно. Счёт — тот же, что у
    /// перецикла: выключенное обслуживание остаётся выключенным, замок
    /// запрещает поднимать туннель, а локальные слушатели держат порты всегда.
    /// Когда поднимать нельзя — человек слышит это словами, а не узнаёт по
    /// молчанию отвалившегося агента.
    #[test]
    fn a_session_stopped_for_nothing_comes_back_or_says_it_is_down() {
        assert_eq!(session_back_refusal(true, "tunnel", None), None, "обслуживание включено, замок открыт — поднимаем");
        assert_eq!(session_back_refusal(true, "local", Some("не указана база")), None, "локальные слушатели держат порты и под замком");
        let why = session_back_refusal(true, "tunnel", Some("не указана база")).expect("замок заперт — туннель не поднимаем");
        assert!(why.contains("выключено"), "{why}");
        let why = session_back_refusal(false, "local", None).expect("обслуживание выключено человеком — не поднимаем");
        assert!(why.contains("выключено"), "{why}");
    }

    #[test]
    fn the_busy_badge_is_yellow() {
        let busy = icon_rgba(TrayState::Busy);
        assert!(busy.chunks(4).any(|p| p == [0xfa, 0xcc, 0x1f, 255]), "no yellow pixel in the busy badge");
        let up = icon_rgba(TrayState::Up);
        assert!(up.chunks(4).any(|p| p == [0x2f, 0x8f, 0x4e, 255]), "no green pixel in the up badge");
    }

    /// Задача «Четыре локальных агента»: id пунктов подменю «Локальные
    /// агенты» разбираются в действие для всех четырёх, незнакомый id —
    /// по-прежнему `None`. Порядок в реестре — файловые агенты, затем
    /// CLI-агенты, как и задумано.
    #[test]
    fn agent_menu_ids_map_to_actions() {
        assert_eq!(menu_action(&agent_menu_id("zed")), Some(MenuAction::Agent("zed")));
        assert_eq!(menu_action(&agent_menu_id("pi")), Some(MenuAction::Agent("pi")));
        assert_eq!(menu_action(&agent_menu_id("claude")), Some(MenuAction::Agent("claude")));
        assert_eq!(menu_action(&agent_menu_id("codex")), Some(MenuAction::Agent("codex")));
        assert_eq!(menu_action("agent:bsl-reference"), None);
        assert_eq!(AGENTS_SUBMENU, "Локальные агенты");
        assert_eq!(editors::AGENTS.iter().map(|d| d.id).collect::<Vec<_>>(), ["zed", "pi", "claude", "codex"]);
    }

    /// Галочка стоит только на `Found::Ours` — остальные состояния из неё не
    /// различимы нарочно, причина отказа идёт отдельно, в журнал. Нечитаемое
    /// состояние (`Err`) — тоже снятая галочка: `Ours` на том, чего мы не
    /// прочитали, был бы обещанием за чужой файл.
    #[test]
    fn the_checkbox_is_checked_only_on_ours() {
        use crate::editors::Found;
        assert!(agent_checked(&Ok(Found::Ours)));
        assert!(!agent_checked(&Ok(Found::Missing)));
        assert!(!agent_checked(&Ok(Found::Absent)));
        assert!(!agent_checked(&Ok(Found::Foreign(vec!["1c".into()]))));
        assert!(!agent_checked(&Err("не прочитать .claude.json".to_string())));
    }

    /// Пункт доступен только когда агенты живут на этой машине и только
    /// если агент на машине вообще есть — любое из двух условий само по
    /// себе не хватает.
    #[test]
    fn an_agent_item_needs_the_agent_present() {
        assert!(agent_available(true));
        assert!(!agent_available(false), "агента нет — нечего включать галочкой");
    }
}
