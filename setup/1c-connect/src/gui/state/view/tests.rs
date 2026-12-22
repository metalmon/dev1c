use super::ViewData;
use crate::gui::{ProjectView, Tab};

fn a_view(dir: &str) -> ProjectView {
    ProjectView { dir: dir.into(), busy: false, facts: None, ok: true, why: String::new() }
}

/// Та же вкладка кадра не просит.
///
/// Зовут эту запись чаще всего именно так: «открой „Связь“» приходит из трея
/// на каждое несохранённое переключение, а вкладка там обычно уже «Связь».
/// Кадр на такую запись был бы кадром ни на что — ровно тем, от чего уходила
/// вся фаза.
#[test]
fn opening_the_tab_that_is_already_open_asks_for_no_frame() {
    let mut v = ViewData::default();
    assert_eq!(v.tab, Tab::Link, "по умолчанию открыта «Связь»");
    assert!(!v.set_tab(Tab::Link), "та же вкладка — не перемена");
    assert!(v.set_tab(Tab::Log), "другая вкладка — перемена");
    assert_eq!(v.tab, Tab::Log);
    assert!(!v.set_tab(Tab::Log), "и она же второй раз — снова не перемена");
}

/// Тот же ответ потока про каталог проекта кадра не просит.
///
/// Поток ходит к git по каждому событию, которое МОГЛО сдвинуть папку, — конец
/// операции, смена текущего соединения, щелчок по вкладке, запись карточки, —
/// а сдвигает оно чаще всего ничего.
#[test]
fn the_same_project_answer_asks_for_no_frame() {
    let mut v = ViewData::default();
    assert!(v.show_project(a_view("D:\\Buh")), "первый ответ — перемена: до него не было ничего");
    assert!(!v.show_project(a_view("D:\\Buh")), "тот же ответ — не перемена");
    assert!(v.show_project(a_view("D:\\other")), "другая папка — перемена");
    assert_eq!(v.project.as_ref().map(|p| p.dir.clone()), Some("D:\\other".to_string()));
}
