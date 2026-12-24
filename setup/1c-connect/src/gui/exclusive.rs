//! Правило взаимного исключения по роду: «живым в роде может быть одно»
//! (замысел «Окно 1c-connect на языке okta-ui», раздел «Правило внутри узла
//! названо»).
//!
//! Род несёт `gui::kinds::group` — свой перечень родов здесь не заводится:
//! это был бы второй носитель факта «сколько родов и в каком порядке», а
//! «один факт — один носитель» эту ветку уже поймало шесть раз (брифа
//! задачи 5).
//!
//! **Свич этот модуль не привязывает ни к чему.** Лист с настоящим свичом
//! заводит задача 4 — её очередь после этой (решение координатора, Ruling
//! 2). Здесь — только правило (`would_turn_off`: кого заберёт включение) и
//! механика вопроса (`ask_before_turning_on`: обычный диалог
//! `okta_ui::Dialog`, взятый у ящика напрямую, не дожидаясь задачи 10).
//! Задача 4 позовёт обе функции из обработчика настоящего свича.

use super::kinds;
use crate::cfg::Connection;
use gpui_kit::component::WindowExt;
// Поимённо, НЕ `gpui_kit::*`: глоб тащит и `gpui::test` — тот же атрибут,
// что `#[gpui::test]` у живых проб с окном (сторож `recursion limit` на
// `#[test]` ниже — находка координатора на прогоне, домашний приём против
// неё и есть эта строка, см. `gui::window::tests`/`gui::tests`).
use gpui_kit::{App, Window};
use okta_ui::{Button, Dialog};
use std::rc::Rc;

/// `okta_ui::Handler` сюда не годится — он под `&ClickEvent` И `&mut Window`
/// разом (`okta_ui::button::Button`/`Dialog::on_close`), а включению карточки
/// ни то, ни другое не нужно: диалог к этому моменту уже закрыт сам
/// (`window.close_dialog` зовётся раньше, в теле кнопки), второй раз окно
/// сюда тащить незачем. Свой алиас — тем же приёмом, что у `SwitchHandler` в
/// `chip.rs`/`ToggleHandler` в `find.rs`: без него поле на функции ловит
/// `clippy::type_complexity`.
type OnHandler = Rc<dyn Fn(&mut App)>;

/// `okta_ui::Handler` не годится и здесь — по тому же доводу, что у
/// `OnHandler` (`&mut Window` не нужен), и вдобавок payload другой: вместо
/// `&ClickEvent` выключению нужен СПИСОК карточек, которых оно коснётся
/// (`would_turn_off`), а не событие щелчка.
type OffHandler = Rc<dyn Fn(&[usize], &mut App)>;

/// Кого выключит включение карточки `turning_on`: ВСЕ остальные карточки
/// того же рода (`kinds::group`), в порядке `cards`. Сама карточка в
/// список не входит; пустой список значит «спрашивать не о чем» — свич
/// включается молча.
///
/// Карточка без рода (роль не распознана — `kinds::group` её не вернёт ни
/// в одной корзине) никого не выключает: у неё нет группы, внутри которой
/// действует исключение.
pub fn would_turn_off(cards: &[Connection], turning_on: usize) -> Vec<usize> {
    for (_, members) in kinds::group(cards) {
        if members.contains(&turning_on) {
            return members.into_iter().filter(|&i| i != turning_on).collect();
        }
    }
    Vec::new()
}

/// Включить карточку `turning_on`, спросив прежде, если включение заберёт
/// у кого-то ещё.
///
/// Список пуст — `on` зовётся сразу и молча, вопроса нет. Не пуст —
/// открывается обычный диалог (`okta_ui::Dialog`): он называет
/// ПОСЛЕДСТВИЕ («это действие отключит другие соединения этой группы: …»),
/// а не переспрашивает «вы уверены» — таким его и держит закон окна для
/// обычных диалогов.
///
/// **Оба замыкания зовутся РОВНО из подтверждения в подвале.** У закрытия
/// крестиком и у «Отмена» (`on_close`) тело пустое: отмена не зовёт ни
/// `on`, ни `off`, и ни одна карточка не тронута (брифа задачи 5, шаг 5) —
/// это видно по самому коду, а не по догадке: мутирующие замыкания нигде,
/// кроме тела кнопки «Включить», не упомянуты.
///
/// Что значит «включить»/«выключить» карточку — решение ЗОВУЩЕГО: этот
/// модуль знает только правило, кого коснётся, а не механику переключения
/// — она свяжется с настоящим листом в задаче 4.
#[allow(dead_code)] // вызывающего пока нет — его заводит задача 4 (тот же приём, что был у `link::list` до задачи 14).
pub fn ask_before_turning_on(
    window: &mut Window,
    cx: &mut App,
    cards: &[Connection],
    turning_on: usize,
    on: impl Fn(&mut App) + 'static,
    off: impl Fn(&[usize], &mut App) + 'static,
) {
    let neighbours = would_turn_off(cards, turning_on);
    if neighbours.is_empty() {
        on(cx);
        return;
    }
    let names: Vec<String> = neighbours.iter().map(|&i| cards[i].name.clone()).collect();
    let says = format!("Это действие отключит другие соединения этой группы: {}", names.join(", "));
    let on: OnHandler = Rc::new(on);
    let off: OffHandler = Rc::new(off);
    // `_window`/`_cx` — позиционные параметры, которых требует сигнатура
    // `WindowExt::open_dialog`, а не что-то забытое: `Dialog::apply` им не
    // пользуется вовсе («cx и window ему тоже не нужны: содержимое красит
    // себя само, при своей собственной отрисовке позже» — докстрока
    // `okta_ui::Dialog::apply`), и строить контент из них здесь нечем.
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let (on, off, neighbours, says) = (on.clone(), off.clone(), neighbours.clone(), says.clone());
        Dialog::new("exclusive-switch", "Включить соединение")
            .says(says)
            .action(
                Button::new("exclusive-switch-confirm", "Включить").primary().on_click(move |_event, window, cx| {
                    window.close_dialog(cx);
                    on(cx);
                    off(&neighbours, cx);
                }),
            )
            .on_close(|_, _, _| {})
            .apply(dialog)
    });
}

#[cfg(test)]
mod tests {
    // Поимённо, НЕ `use super::*;`: тот же довод, что у модульного импорта
    // выше — `use super::*;` в пробах уже затягивало `gpui::test` в этом
    // дереве (`gui::tests`), и лечилось там явной отменой
    // (`use core::prelude::v1::test;`). Здесь глоб родителя сам уже чист
    // (см. правку выше), но проба — не место держать второй способ
    // наступить на ту же находку: нужны только две вещи, они и названы.
    use super::would_turn_off;
    use crate::cfg::Connection;

    fn card(name: &str, mode: &str, role: &str) -> Connection {
        Connection { name: name.into(), mode: mode.into(), role: role.into(), ..Connection::default() }
    }

    #[test]
    fn turning_on_in_an_empty_kind_asks_nothing() {
        // «Подключаюсь сам» здесь только одна карточка — отнимать не у кого.
        let cards = [card("Заказчик", "tunnel", "dial"), card("Контора", "local", "accept")];
        assert!(would_turn_off(&cards, 0).is_empty(), "в роде нет живых — отнимать не у кого, и вопрос был бы пустым");
    }

    #[test]
    fn turning_on_names_every_live_neighbour_of_the_same_kind() {
        // Три карточки одного рода — включение первой называет ОБЕИХ остальных, не одну.
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial"), card("Заказчик В", "tunnel", "dial")];
        let mut got = would_turn_off(&cards, 0);
        got.sort_unstable();
        assert_eq!(got, vec![1, 2], "живым в роде может быть одно — включение отнимает у ВСЕХ соседей, не у одного");
    }

    #[test]
    fn a_live_connection_of_another_kind_is_not_touched() {
        let other_kind = 1;
        let cards = [card("Заказчик", "tunnel", "dial"), card("Контора", "local", "accept")];
        assert!(!would_turn_off(&cards, 0).contains(&other_kind), "исключение идёт по роду: соседи из другого рода уживаются");
    }

    #[test]
    fn the_card_being_turned_on_is_not_in_its_own_list() {
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial")];
        assert!(!would_turn_off(&cards, 0).contains(&0), "иначе окно сказало бы, что действие отключит то, что оно включает");
    }

    /// Шаг 5 брифа, на том слое, который эта задача правда контролирует:
    /// спрашивать — не значит менять. `would_turn_off` берёт `&[Connection]`
    /// — ОБЩУЮ ссылку, и уже этим физически не может ничего поменять;
    /// клики по настоящему диалогу эта проба не разыгрывает (щёлкать по
    /// окну синтетически здесь не умеют и не пытаются — это дело владельца,
    /// живым прогоном), но до ответа человека ни одна карточка не тронута,
    /// и это держит сам компилятор, а не обещание прозой.
    #[test]
    fn asking_about_a_turn_on_does_not_touch_any_card() {
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial")];
        let before = cards.clone();
        let off = would_turn_off(&cards, 0);
        assert_eq!(off, vec![1]);
        assert_eq!(cards, before, "спросить — не значит сделать: ни одна карточка не тронута самим вопросом");
    }
}
