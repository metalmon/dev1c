//! Шрифт Zed (IBM Plex Sans) и нейтральная палитра — данные, общие для двух
//! окон комплекта. Поведение (выбор темы, тема меню трея) остаётся там, где
//! оно нужно: это модуль данных, не слой над GPUI.
//!
//! Палитра снята с «1С:Такси» и заменена 5.12.2026: жёлтым были залиты целые
//! поверхности (заголовок окна, боковая панель, всплывающие списки), и окно
//! читалось как веб-страница в рамке. Теперь грунты нейтральные, границы
//! волосяные, а жёлтый 1С остался ровно в трёх ролях — главное действие,
//! кольцо фокуса, выделение текста. Это закреплено тестом ниже.

use gpui_kit::component::{Theme, ThemeRegistry};
use gpui_kit::App;
use std::borrow::Cow;

pub const LIGHT: &str = "1C Light";
pub const DARK: &str = "1C Dark";
pub const THEME_JSON: &str = include_str!("../theme/1c.json");

/// Шрифт окна в текстовую систему. Звать из `launch` сразу после
/// `gpui_kit::init`, до первого окна.
pub fn fonts(cx: &mut App) {
    let _ = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf").as_slice()),
    ]);
}

/// Палитра: обе темы из вшитого JSON становятся светлой и тёмной темой
/// приложения. Какую из них показывать, решает тот, кто зовёт (`Theme::change`).
///
/// Паника здесь намеренна: JSON вшит в двоичный файл на сборке, и его разбор
/// с обоими именами тем проверяет тест ниже — сломаться это может только при
/// правке самого файла, и тогда лучше сразу и громко.
pub fn palette(cx: &mut App) {
    let reg = ThemeRegistry::global_mut(cx);
    reg.load_themes_from_str(THEME_JSON).expect("theme json");
    let (light, dark) = (reg.themes()[LIGHT].clone(), reg.themes()[DARK].clone());
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
}

#[cfg(test)]
mod tests {
    use super::{DARK, LIGHT, THEME_JSON};
    use gpui_kit::component::ThemeSet;

    #[test]
    fn theme_file_has_one_light_and_one_dark_theme_at_the_window_scale() {
        let set: ThemeSet = serde_json::from_str(THEME_JSON).unwrap();
        let names: Vec<_> = set.themes.iter().map(|t| (t.name.to_string(), t.mode.is_dark())).collect();
        assert_eq!(names, vec![(DARK.into(), true), (LIGHT.into(), false)]);
        for t in &set.themes {
            assert_eq!((t.radius, t.radius_lg, t.shadow), (Some(4), Some(6), Some(false)));
            assert_eq!((t.font_family.as_deref(), t.font_size), (Some("IBM Plex Sans"), Some(13.)));
            assert!(t.colors.primary.is_some() && t.colors.ring.is_some());
            assert_eq!(t.colors.primary.as_deref(), Some("#FACC1F"));
        }
    }

    /// Жёлтый 1С — акцент, а не грунт: заливать им поверхности окну запрещено.
    ///
    /// Проверяется не «красиво», а ровно то решение владельца 5.12.2026: жёлтый
    /// живёт на главном действии, кольце фокуса и выделении — и больше нигде.
    /// Раньше им были залиты заголовок окна, боковая панель и всплывающий
    /// список, и это и читалось «заезженным веб-стилем».
    #[test]
    fn yellow_fills_no_surface() {
        // По ключам самого JSON, а не по полям `ThemeSet`: спрашиваем ровно то,
        // что написано в файле, и список поверхностей читается здесь же.
        let v: serde_json::Value = serde_json::from_str(THEME_JSON).unwrap();
        for t in v["themes"].as_array().unwrap() {
            let (name, colors) = (t["name"].as_str().unwrap(), &t["colors"]);
            for key in [
                "background",
                "title_bar.background",
                "sidebar.background",
                "popover.background",
                "secondary.background",
                "muted.background",
                "accent.background",
                "group_box.background",
                "tab_bar.segmented.background",
            ] {
                let got = colors[key].as_str().unwrap_or_default().to_ascii_uppercase();
                assert!(
                    !got.starts_with("#FACC1F") && !got.starts_with("#FBED9E") && !got.starts_with("#FFFBE3"),
                    "{name}: поверхность {key} залита жёлтым ({got})"
                );
            }
        }
    }
}
