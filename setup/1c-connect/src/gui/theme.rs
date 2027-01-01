//! Выбор темы окна: система/светлая/тёмная, хранится в комплекте и
//! переживает перезапуск программы. Сами шрифт и палитра — у ящика okta-ui
//! (`okta_ui::theme`), здесь только накладка отличий 1С (`PALETTE_1C`) и
//! выбор половины.

use common::kit::Kit;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::App;

pub const STATE_KEY: &str = "theme";

/// Выбор темы: система или явно светлая/тёмная.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Choice {
    #[default]
    System,
    Light,
    Dark,
}

impl Choice {
    pub fn parse(s: &str) -> Choice {
        match s {
            "light" => Choice::Light,
            "dark" => Choice::Dark,
            _ => Choice::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Light => "light",
            Choice::Dark => "dark",
        }
    }

    pub fn load(kit: &Kit) -> Choice {
        kit.state_get(STATE_KEY).map(|s| Choice::parse(&s)).unwrap_or_default()
    }

    pub fn store(self, kit: &Kit) -> anyhow::Result<()> {
        kit.state_set(STATE_KEY, self.as_str())
    }
}

/// Тема контекстного меню трея: Win32 не знает «как система», ему нужен
/// прямой ответ.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuMode {
    Light,
    Dark,
}

/// Какой теме следовать меню при выборе `choice` и системной теме `system_dark`.
pub fn menu_mode(choice: Choice, system_dark: bool) -> MenuMode {
    match choice {
        Choice::Light => MenuMode::Light,
        Choice::Dark => MenuMode::Dark,
        Choice::System if system_dark => MenuMode::Dark,
        Choice::System => MenuMode::Light,
    }
}

/// Перекрашивает меню трея: его рисует Win32 мимо GPUI, и светлым на тёмном
/// рабочем столе оно выглядит чужим.
///
/// API недокументирован: `uxtheme.dll` отдаёт `SetPreferredAppMode` (ординал
/// 135) и `FlushMenuThemes` (136) только по номеру, без имён; так к ним ходят
/// Проводник, Notepad++ и wxWidgets. Появились в Windows 10 1903 — на более
/// старых системах ординалов нет, и тогда молча ничего не делаем.
#[cfg(windows)]
pub fn apply_menu_theme(mode: MenuMode) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;

    let name: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
    unsafe {
        let lib = LoadLibraryW(name.as_ptr());
        if lib.is_null() {
            return;
        }
        // Как `MAKEINTRESOURCE`: номер ординала лежит в младшем слове
        // «указателя» на имя.
        let (Some(set), Some(flush)) = (GetProcAddress(lib, 135 as *const u8), GetProcAddress(lib, 136 as *const u8)) else {
            return;
        };
        let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
        let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
        set(match mode {
            MenuMode::Dark => FORCE_DARK,
            MenuMode::Light => FORCE_LIGHT,
        });
        flush();
    }
}

#[cfg(not(windows))]
pub fn apply_menu_theme(_mode: MenuMode) {}

/// Накладка на палитру ящика okta-ui: только отличия 1С, остальные из
/// шестидесяти с лишним ключей `theme/okta.json` ящика остаются как есть —
/// `okta_ui::theme::install_with` сводит наложение над базой по имени
/// (`themes[].name` — `"Okta Light"`/`"Okta Dark"`, не по порядку), а не
/// заменяет её целиком.
///
/// Пути ключей — те же, что в `ThemeConfigColors` ящика: `primary.background`
/// и `primary.foreground` (не `primary`/`primary-foreground` — со сверкой
/// ключей внутри `install_with` такие имена отказали бы «неизвестный ключ»,
/// проверено по вшитому `theme/okta.json` ящика и его исходнику `src/theme.rs`
/// в `okta-ui` 0.3.0).
///
/// Числа — по замеру WCAG (`docs/superpowers/specs/2026-12-23-okta-ui-changes.md`,
/// раздел «Заливка и тонкий знак — разные случаи», перемерено здесь против
/// настоящей бумаги ящика `#F5F2EE`, не против белого, которым мерено в
/// спеке — ревью задачи 1 нашло расхождение):
/// - заливка основной кнопки и её текст одни на обе половины — жёлтый 1С
///   `#FACC1F` с текстом `#262120` даёт 10,4 : 1 (нужно от 4,5 тексту);
/// - тонкий знак (кольцо фокуса, волосяная линия, значок) тем же жёлтым на
///   светлой бумаге `#F5F2EE` читается 1,37 : 1 — ниже порога 3, поэтому
///   светлая половина берёт для него глубокий янтарь `#A8730A` (3,67 : 1 на
///   той же бумаге — запас меньше, чем казалось по белому, но порог берёт);
/// - тёмная половина кольцо не называет: ящиковое (`#E9E4DD` на `#1C1A17`)
///   уже выше порога, и называть неизменное завело бы вторую меру того же
///   факта.
pub const PALETTE_1C: &str = r##"{
    "themes": [
        {
            "name": "Okta Light",
            "colors": {
                "primary.background": "#FACC1F",
                "primary.foreground": "#262120",
                "ring": "#A8730A"
            }
        },
        {
            "name": "Okta Dark",
            "colors": {
                "primary.background": "#FACC1F",
                "primary.foreground": "#262120"
            }
        }
    ]
}"##;

/// Применяет выбор: кладёт накладку заново и переключает половину — `System`
/// разрешается в `Light`/`Dark` по системному виду, `Light`/`Dark` — явно.
///
/// Половину меняет только `okta_ui::theme::mode`, а не `Theme::change`
/// напрямую: `mode` зовёт следом свой `apply_scrollbar`, который чинит
/// ширину бегунка полосы прокрутки, стёртую `Theme::change`/`sync_base`
/// набора до умолчания (докстрока `okta_ui::theme::mode`); тем же путём шёл
/// бы и `Theme::sync_system_appearance`, если звать его отдельно — поэтому
/// `System` здесь только читает `cx.window_appearance()`, а меняет половину
/// всё равно `okta_ui::theme::mode`, одной дорогой с `Light`/`Dark`.
///
/// `install_with` зовётся при каждом применении, не только при запуске:
/// склад тем ящика не умеет заменить уже лежащую запись (докстрока
/// `install_with`), и второй дороги «просто переключить половину уже
/// положенной палитры» заводить незачем — она и так не нужна: `mode` не
/// кладёт половины в склад, а только просит набор перечитать ту, что туда
/// положил `install_with`.
pub fn apply(choice: Choice, cx: &mut App) {
    // Отказ проглочен сознательно, и не ради удобства: `install_with`
    // объединяет в одном `Result` два разных факта — отказ НАШЕЙ накладки
    // (был бы недоделкой этой задачи, окно молча осталось бы без жёлтого) и
    // отказ `add_fonts` (законный на чужой машине без нужного шрифтового
    // бэкенда — пример из докстроки `okta_ui::theme::install`, Астра,
    // машина заказчика). Сказать громко здесь нечем: журнал встаёт позже
    // (`gui/mod.rs`, `theme::install` зовётся до `Journal::install`), и
    // заводить для одной этой строки отдельный путь наружу — решать
    // отдельной задачей, не этой.
    //
    // Поэтому глушить его молча стало ПРАВИЛЬНЫМ, а не удобным: первый
    // факт доказан пробой `the_overlay_reaches_what_the_organs_read` —
    // `PALETTE_1C` зовёт настоящий `install_with` и проверяет, что отказа
    // нет, на каждом прогоне. Значит в собранном бинарнике из двух фактов
    // остаётся только второй, законный, и это место можно глушить, не
    // разбирая текст отказа (вторая мера того же факта, которую сверяет
    // сам ящик — второй разбор здесь разошёлся бы с ним на следующей же
    // версии). Если у `install_with` появится третий источник отказа —
    // это место придётся пересмотреть.
    let _ = okta_ui::theme::install_with(cx, Some(PALETTE_1C));

    let mode = match choice {
        Choice::Light => ThemeMode::Light,
        Choice::Dark => ThemeMode::Dark,
        Choice::System => cx.window_appearance().into(),
    };
    okta_ui::theme::mode(mode, cx);

    // Читаем уже применённый режим: для `System` он и есть ответ системы.
    apply_menu_theme(menu_mode(choice, Theme::global(cx).is_dark()));
}

/// Накладка, шрифты (их везёт сам ящик) и выбранная тема. Звать из `launch`
/// сразу после `gpui_kit::init`.
pub fn install(kit: &Kit, cx: &mut App) {
    apply(Choice::load(kit), cx);
}

#[cfg(test)]
mod tests {
    use super::{menu_mode, Choice, MenuMode, PALETTE_1C};
    use common::kit::Kit;

    /// Половина накладки по имени, а не по порядку в массиве — имя и есть
    /// то, чем `okta_ui::theme::install_with` находит половину в палитре
    /// ящика; проверять по индексу значило бы утверждать то, что накладка не
    /// обещает (докстрока `okta_ui::theme::install_with`: «названная половина
    /// ищется по имени, а не по порядку»).
    fn half<'a>(v: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
        v["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("половина {name:?} не названа накладкой"))
    }

    /// Дефект листа (брифа задачи 1): данный там образец пробы проверял
    /// `light["primary"]`/`light["primary-foreground"]` — ключей с такими
    /// именами в палитре ящика нет вовсе. Путь у набора —
    /// `primary.background`/`primary.foreground`
    /// (`gpui-component-0.7.3/src/theme/schema.rs`, `#[serde(rename =
    /// …)]` у `ThemeConfigColors`, и теми же именами размечен
    /// `okta-ui-0.3.0/theme/okta.json`); с именами брифа сверка ключей внутри
    /// `install_with` отказала бы словами «наложение называет неизвестный
    /// ключ», и причина всплыла бы не здесь, а только при живом запуске
    /// окна.
    #[test]
    fn the_overlay_names_the_yellow_and_its_text() {
        let v: serde_json::Value = serde_json::from_str(PALETTE_1C).unwrap();
        let light = &half(&v, "Okta Light")["colors"];
        assert_eq!(light["primary.background"], "#FACC1F", "жёлтый 1С — заливка основной кнопки");
        assert_eq!(light["primary.foreground"], "#262120", "текст на жёлтом: 10,4 : 1");
    }

    /// Находка 1 ревью задачи 1: обе пробы выше читают `PALETTE_1C` как
    /// `serde_json::Value` и сверяют её с теми же именами ключей, по
    /// которым сами индексируют, — опечатку переименованного ключа (ровно
    /// как `primary`/`primary-foreground` в листе) они не поймают, если
    /// проба и накладка сойдутся на одном неверном имени. Единственная
    /// дорога, которая сверяет имена с НАСТОЯЩИМ образцом ящика, —
    /// `okta_ui::theme::install_with`; эта проба зовёт её на живом `App`, по
    /// образцу `an_overlay_reaches_what_the_organs_read` самого ящика
    /// (`okta-ui` 0.3.0, `src/theme.rs`).
    #[gpui::test]
    fn the_overlay_reaches_what_the_organs_read(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            let outcome = okta_ui::theme::install_with(cx, Some(PALETTE_1C));
            assert!(outcome.is_ok(), "накладка обязана лечь на палитру ящика без отказа: {outcome:?}");

            use gpui_kit::component::ActiveTheme;
            let yellow: gpui::Hsla = gpui::rgb(0xFACC1F).into();
            assert_eq!(cx.theme().primary, yellow, "орган обязан увидеть жёлтый 1С, а не ящиковый primary");
        });
    }

    /// Заливка одна на обе половины, тонкий знак — нет: жёлтым кольцом на
    /// настоящей бумаге ящика `#F5F2EE` 1,37 : 1 (ниже порога 3 для признака
    /// фокуса), поэтому светлая половина берёт глубокий янтарь `#A8730A`
    /// (3,67 : 1 на той же бумаге). Тёмная кольцо не называет вовсе —
    /// ящиковое там уже выше порога, и второй мерой того же факта накладка
    /// его не дублирует.
    #[test]
    fn the_thin_mark_takes_amber_only_where_yellow_is_not_enough() {
        let v: serde_json::Value = serde_json::from_str(PALETTE_1C).unwrap();
        let light = half(&v, "Okta Light");
        let dark = half(&v, "Okta Dark");
        assert_eq!(light["colors"]["ring"], "#A8730A", "на бумаге жёлтое кольцо 1,37 : 1 — ниже порога 3");
        assert_eq!(light["colors"]["primary.background"], "#FACC1F", "заливка кнопки — жёлтый, и в светлой тоже");
        assert_eq!(dark["colors"]["primary.background"], "#FACC1F", "заливка кнопки одна на обе половины");
        assert!(
            dark["colors"].get("ring").is_none(),
            "тёмное кольцо ящика уже выше порога — называть неизменное завело бы вторую меру факта"
        );
    }

    #[test]
    fn theme_choice_round_trips_through_kit_state_and_defaults_to_system() {
        let dir = std::env::temp_dir().join(format!("onec-connect-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kit = Kit::at(&dir);
        assert_eq!(Choice::load(&kit), Choice::System);
        Choice::Dark.store(&kit).unwrap();
        assert_eq!(Choice::load(&kit), Choice::Dark);
        assert_eq!(Choice::parse("garbage"), Choice::System);
        let _ = std::fs::remove_dir_all(&kit.root);
    }

    #[test]
    fn menu_mode_follows_the_choice_and_the_system_only_when_asked() {
        assert_eq!(menu_mode(Choice::Light, true), MenuMode::Light);
        assert_eq!(menu_mode(Choice::Dark, false), MenuMode::Dark);
        assert_eq!(menu_mode(Choice::System, true), MenuMode::Dark);
        assert_eq!(menu_mode(Choice::System, false), MenuMode::Light);
    }
}
