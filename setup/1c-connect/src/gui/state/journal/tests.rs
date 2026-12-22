//! Пробы журнала: сама работа — без gpui, сущность — с живым `App`.
//!
//! Разделение здесь не формальное. `JournalData` — обычная структура с
//! методами, и всё, что журнал РЕШАЕТ (растёт ли непрочитанное, склеилась ли
//! строка, говорили ли уже об этой карточке), проверяется прямо, без окна и
//! без приложения. Живой `App` нужен ровно двум пробам — тем, что проверяют
//! саму проводку глобала и сущности.

use super::*;
use crate::gui::{Kind, Line, Tab, Ui};
use common::kit::Kit;

/// Свой каталог на пробу: `push` пишет строку на диск (`journal::write`), и
/// две пробы в одном каталоге мешали бы друг другу.
fn kit_for_test() -> Kit {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("onec-connect-journal-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Kit::at(dir)
}

fn warn(text: &str) -> Line {
    Line { kind: Kind::Warn, text: text.to_string() }
}

/// Бейдж считает ЗАПИСИ ленты, а не строки: склеенный повтор второй цифры не
/// добавляет (Important 5 ревью всей ветки). Правило живёт в `push`, и
/// проверяется оно здесь — без окна, без приложения, без `Ui`.
#[test]
fn a_glued_repeat_adds_no_unread() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    for _ in 0..5 {
        assert!(data.push(&kit, warn("включить нельзя"), true, false), "строка ложится в список всегда");
    }
    assert_eq!(data.log.len(), 5, "строк в журнале столько, сколько положили");
    assert_eq!(data.unread, 1, "пять одинаковых подряд — одна запись ленты, одна цифра бейджу");
    data.push(&kit, Line { kind: Kind::Ok, text: "сохранено".into() }, true, false);
    assert_eq!(data.unread, 2, "чужая строка разрывает склейку");
}

/// Журнал на экране — непрочитанного не прибавляется: человек видит строку в
/// ту же секунду, и цифра бейджу ни к чему.
#[test]
fn a_line_seen_on_screen_counts_as_read() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    data.push(&kit, warn("раз"), true, true);
    assert_eq!(data.unread, 0, "вкладка открыта — считать нечего");
    data.push(&kit, warn("два"), true, false);
    assert_eq!(data.unread, 1);
}

/// `note_line_seen` — та же строка, но без прибавки к непрочитанному.
#[test]
fn a_seen_line_lands_without_raising_the_badge() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    data.push(&kit, warn("замок заперт"), false, false);
    assert_eq!(data.log.len(), 1, "строка всё равно лежит в журнале — почитать её можно");
    assert_eq!(data.unread, 0, "но не как находку");
}

/// Потолок `LOG_CAP` режет СТАРЫЕ строки, а не новые.
#[test]
fn the_ceiling_drops_the_oldest_lines() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    for i in 0..crate::journal::LOG_CAP + 5 {
        data.push(&kit, Line { kind: Kind::Say, text: i.to_string() }, true, false);
    }
    assert_eq!(data.log.len(), crate::journal::LOG_CAP);
    assert_eq!(data.log[0].text, "5", "первые пять уехали, последние остались");
    // Бейдж растёт ЗА потолок, и это нарочно: потолок — про память ленты, а
    // счётчик — про то, сколько строк человек не читал. Утверждение приехало
    // сюда из снятой пробы `log/tests.rs` (находка ревью задачи 2: там
    // комментарий обещал, что весь счёт непрочитанного уехал в пробы
    // сущности, а это утверждение не приехало никуда).
    assert_eq!(data.unread, crate::journal::LOG_CAP + 5, "непрочитанное считает ЗАПИСИ, а не то, что влезло в ленту");
}

/// Метки «уже сказано» отвечают «переменилось ли» — по этому ответу зовущий
/// и решает, говорить ли, а не гадает сам.
#[test]
fn the_already_said_marks_answer_whether_anything_changed() {
    let mut data = JournalData::new(false);

    let notes = vec!["в current опечатка".to_string()];
    assert!(data.note_read_notes(&notes), "первый раз — сказать надо");
    assert!(!data.note_read_notes(&notes), "тот же список — уже сказано");
    assert!(data.note_read_notes(&[]), "список опустел — это тоже перемена");

    assert!(data.note_gone_keys(&["ssh_host".to_string()]));
    assert!(!data.note_gone_keys(&["ssh_host".to_string()]));

    let card = crate::cfg::Connection { name: "Ромашка".into(), ..Default::default() }.id();
    assert!(data.note_orphan(card.clone()), "о сиротстве этой карточки ещё не говорили");
    assert!(!data.note_orphan(card), "и второй раз не скажем");

    assert!(data.note_licence(crate::licence::State::Expired), "срок сменился");
    assert!(!data.note_licence(crate::licence::State::Expired), "и не сменился снова");
}

/// Обнуление нуля и чистка пустого — не перемена, и кадра не стоят: по этим
/// ответам решается `cx.notify()`.
#[test]
fn nothing_to_do_is_not_a_change() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    assert!(!data.mark_read(), "непрочитанных не было — обнулять нечего");
    assert!(!data.clear(), "журнал пуст — чистить нечего");
    data.push(&kit, warn("раз"), true, false);
    assert!(data.mark_read(), "была одна — обнулили");
    assert!(data.clear(), "строка была — почистили");
    assert!(data.log.is_empty());
}

/// Строка уезжает на диск тем же текстом, каким легла в список окна: журнал
/// один (закон 2 спеки).
#[test]
fn the_line_goes_to_the_file_too() {
    let kit = kit_for_test();
    let mut data = JournalData::new(false);
    data.push(&kit, warn("Порт занят"), true, false);
    let text = std::fs::read_to_string(kit.state_path(crate::journal::LOG_FILE)).unwrap();
    assert!(text.contains("Порт занят"), "{text:?}");
}

/// Проводка: глобал ставится, сущность читается, запись доезжает до чтения.
///
/// Вот ради чего заведена тестовая оснастка GPUI (`gpui-pre/test-support`):
/// `Entity<JournalData>` без живого `App` не родить, а проверить надо именно
/// дорогу «глобал → сущность → чтение», а не арифметику выше.
#[gpui::test]
fn the_global_holds_the_entity_and_a_write_reaches_a_read(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Journal::install(cx, false);
        cx.set_global(Ui::for_test());
        // Вид — рядом: `note_line` спрашивает у него открытую вкладку, чтобы
        // решить, растёт ли непрочитанное (задача 6).
        crate::gui::state::View::install(cx);
        crate::gui::note_line(cx, Line { kind: Kind::Ok, text: "готово".into() });
        let lines = crate::gui::journal_lines(cx);
        assert_eq!(lines.len(), 1, "строка доехала до чтения через сущность");
        assert_eq!(lines[0].text, "Готово", "и с заглавной: `capitalized` стоит до записи на диск");
        assert_eq!(crate::gui::journal_unread(cx), 1, "окна нет — строка непрочитанная");
        crate::gui::mark_journal_read(cx);
        assert_eq!(crate::gui::journal_unread(cx), 0);
    });
}

/// Выбранная вкладка «Журнал» САМА ПО СЕБЕ бейдж не держит: пока окно спрятано,
/// человек строки не видел, и счётчик растёт. Мера та же, что у `push` выше,
/// но проверяется ЧЕРЕЗ `Ui`: ровно здесь живёт перевод «что в глобале» в «что на
/// экране», и соврать он может самостоятельно.
///
/// Имя было `an_open_log_tab_keeps_the_badge_at_zero` и лгало: оно обещало ноль, а
/// проба утверждала единицу — и была права (находка ревью задачи 2).
#[gpui::test]
fn a_selected_log_tab_alone_does_not_hold_the_badge(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Journal::install(cx, false);
        cx.set_global(Ui::for_test());
        // Вкладка уехала в сущность вида (задача 6), и ставится она той же
        // дорогой, какой это делает окно.
        crate::gui::state::View::install(cx);
        crate::gui::view_update(cx, |v, _| v.tab = Tab::Log);
        // Окна нет — вкладка «на виду» сама по себе не считается: бейдж
        // растёт, пока окно спрятано, даже если вкладка выбрана та.
        crate::gui::note_line(cx, Line { kind: Kind::Ok, text: "при спрятанном окне".into() });
        assert_eq!(crate::gui::journal_unread(cx), 1, "окна нет — человек строки не видел");
    });
}
