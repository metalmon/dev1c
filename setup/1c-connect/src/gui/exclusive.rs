//! Правило взаимного исключения по роду: «живым в роде может быть одно»
//! (замысел «Окно 1c-connect на языке okta-ui», раздел «Правило внутри узла
//! названо»).
//!
//! Род несёт `gui::kinds::group` — свой перечень родов здесь не заводится:
//! это был бы второй носитель факта «сколько родов и в каком порядке», а
//! «один факт — один носитель» эту ветку уже поймало шесть раз (брифа
//! задачи 5).
//!
//! **Живость — своя мера, не вторая.** Important 2 ревью этой задачи:
//! первая редакция `would_turn_off` называла ВСЕХ соседей по роду, не
//! спрашивая, включены ли они на самом деле — три карточки «подключаюсь
//! сам», все выключенные, и включение первой называло бы последствием то,
//! чего нет. Живость карточки по имени уже выразима в доме тем же
//! приёмом, что берёт `link::list` (`link: &dyn Fn(&str) -> Option<State>`,
//! `State::is_on`) — эта же мера взята здесь, а не заведена заново.
//!
//! **Свич этот модуль не привязывает ни к чему.** Лист с настоящим свичом
//! заводит задача 4 — её очередь после этой (решение координатора, Ruling
//! 2). Здесь — только правило (`would_turn_off`: кого заберёт включение) и
//! механика вопроса (`ask_before_turning_on`: обычный диалог
//! `okta_ui::Dialog`, взятый у ящика напрямую, не дожидаясь задачи 10).
//! Задача 4 позовёт обе функции из обработчика настоящего свича.

use super::kinds;
use crate::cfg::Connection;
use crate::session::State;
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

/// Кого выключит включение карточки `turning_on`: ЖИВЫХ соседей по роду
/// (`kinds::group`), в порядке `cards`. Сама карточка в список не входит;
/// пустой список значит «спрашивать не о чем» — свич включается молча. Это
/// держится в ДВУХ случаях: в роде нет других карточек вовсе, или они
/// есть, но ни одна не жива (Important 2 — живость проверяется, а не
/// предполагается по самому факту существования карточки).
///
/// Живость читает `link` — тот же приём и тот же носитель факта, что у
/// `link::list` (`link: &dyn Fn(&str) -> Option<State>`): карточка жива,
/// если `link(&её имени)` вернула состояние и `State::is_on()` на нём
/// истинно. Второй меры живости (свой флаг, своя проверка) не заводится.
pub fn would_turn_off(cards: &[Connection], turning_on: usize, link: &dyn Fn(&str) -> Option<State>) -> Vec<usize> {
    for (_, members) in kinds::group(cards) {
        if members.contains(&turning_on) {
            return members
                .into_iter()
                .filter(|&i| i != turning_on)
                .filter(|&i| link(&cards[i].name).is_some_and(|s| s.is_on()))
                .collect();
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
/// **Оба замыкания зовутся РОВНО из подтверждения в подвале.** Проба
/// `canceling_the_dialog_never_reaches_the_on_or_off_closures` держит это
/// не прозой, а текстом исходника: тело `.on_close(...)` не вправе
/// содержать `on(`/`off(`, тело `.on_click(...)` кнопки «Включить» —
/// обязано их содержать. Отмена ничего не меняет не потому, что мы
/// обещали, а потому, что звать там действительно нечего.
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
    link: &dyn Fn(&str) -> Option<State>,
    on: impl Fn(&mut App) + 'static,
    off: impl Fn(&[usize], &mut App) + 'static,
) {
    let neighbours = would_turn_off(cards, turning_on, link);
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
    use crate::session::State;

    fn card(name: &str, mode: &str, role: &str) -> Connection {
        Connection { name: name.into(), mode: mode.into(), role: role.into(), ..Connection::default() }
    }

    /// Живость по имени, минимальная: названные живы (`State::Connecting` —
    /// тоже «жив», `is_on()` не требует именно `Up`), остальные не известны
    /// (`None`) — ровно то, что сегодня и есть у карточки, которая не
    /// текущая (`link::transport_of`).
    fn live<'a>(names: &'a [&'a str]) -> impl Fn(&str) -> Option<State> + 'a {
        move |name| names.contains(&name).then_some(State::Connecting)
    }

    #[test]
    fn turning_on_in_an_empty_kind_asks_nothing() {
        // «Подключаюсь сам» здесь только одна карточка — отнимать не у кого,
        // даже если бы она была жива.
        let cards = [card("Заказчик", "tunnel", "dial"), card("Контора", "local", "accept")];
        assert!(
            would_turn_off(&cards, 0, &live(&["Заказчик", "Контора"])).is_empty(),
            "в роде нет других карточек — отнимать не у кого, и вопрос был бы пустым"
        );
    }

    /// Important 2 ревью задачи 5 — прямой довод, который прежняя редакция
    /// не ловила: карточки того же рода есть, но они ВЫКЛЮЧЕНЫ. Диалог не
    /// открывается не потому, что рода нет, а потому, что живых нет.
    #[test]
    fn turning_on_asks_nothing_when_every_neighbour_of_the_kind_is_off() {
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial"), card("Заказчик В", "tunnel", "dial")];
        assert!(
            would_turn_off(&cards, 0, &live(&[])).is_empty(),
            "три карточки одного рода, но ни одна не жива — называть последствие, которого нет, нельзя"
        );
    }

    #[test]
    fn turning_on_names_every_live_neighbour_of_the_same_kind() {
        // Три карточки одного рода, ОБЕ соседние живы — включение первой
        // называет ОБЕИХ, не одну; порядок — в порядке `cards`, без сортировки
        // в пробе (докстрока `would_turn_off`: «в порядке cards»).
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial"), card("Заказчик В", "tunnel", "dial")];
        let got = would_turn_off(&cards, 0, &live(&["Заказчик Б", "Заказчик В"]));
        assert_eq!(got, vec![1, 2], "живым в роде может быть одно — включение отнимает у ВСЕХ живых соседей, не у одного");
    }

    /// Усилено против Minor ревью задачи 5: прежняя редакция брала тот же
    /// срез, что проба «пустой род», и её утверждение было строго слабее
    /// `is_empty()` — покраснеть без первой пробы не могло. Здесь список
    /// НЕПУСТ (сосед того же рода жив и назван), а карточка другого рода —
    /// тоже жива, но в списке её нет: проверяется именно граница по роду, а
    /// не пустой список, в котором чего угодно «нет».
    #[test]
    fn a_live_connection_of_another_kind_is_not_touched() {
        let other_kind = 2;
        let cards = [
            card("Заказчик", "tunnel", "dial"),
            card("Заказчик Б", "tunnel", "dial"),
            card("Контора", "local", "accept"),
        ];
        let got = would_turn_off(&cards, 0, &live(&["Заказчик Б", "Контора"]));
        assert_eq!(got, vec![1], "живой сосед своего рода назван");
        assert!(!got.contains(&other_kind), "исключение идёт по роду: живой сосед из другого рода не тронут");
    }

    #[test]
    fn the_card_being_turned_on_is_not_in_its_own_list() {
        // Обе карточки живы, включая саму себя — исключение самой себя
        // держится опознанием «это она», а не тем, что она якобы не жива.
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial")];
        let got = would_turn_off(&cards, 0, &live(&["Заказчик А", "Заказчик Б"]));
        assert!(!got.contains(&0), "иначе окно сказало бы, что действие отключит то, что оно включает");
    }

    /// Шаг 5 брифа, на том слое, который эта функция правда контролирует:
    /// спрашивать — не значит менять. `would_turn_off` берёт `&[Connection]`
    /// — ОБЩУЮ ссылку, и уже этим физически не может ничего поменять.
    /// Доказательство «отмена у настоящего диалога ничего не меняет» —
    /// отдельной пробой ниже (`canceling_the_dialog_never_reaches_…`), не
    /// здесь: эта проба о чистоте запроса, та — о коде обработчиков.
    #[test]
    fn asking_about_a_turn_on_does_not_touch_any_card() {
        let cards = [card("Заказчик А", "tunnel", "dial"), card("Заказчик Б", "tunnel", "dial")];
        let before = cards.clone();
        would_turn_off(&cards, 0, &live(&["Заказчик Б"]));
        assert_eq!(cards, before, "спросить — не значит сделать: ни одна карточка не тронута самим вопросом");
    }

    /// Снимает `//` и `/* */` комментарии — тем же приёмом, что
    /// `panel::strip_comments`/`okta-ui/tests/the_shell_reads_the_layout.rs`:
    /// честный комментарий, упомянувший `on(`/`off(` словами, не должен
    /// подделать находку.
    fn strip_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut rest = src;
        while !rest.is_empty() {
            if rest.starts_with("//") {
                match rest.find('\n') {
                    Some(nl) => rest = &rest[nl..],
                    None => rest = "",
                }
            } else if rest.starts_with("/*") {
                match rest.find("*/") {
                    Some(end) => rest = &rest[end + 2..],
                    None => rest = "",
                }
            } else {
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
        out
    }

    /// Тело `ask_before_turning_on` из собственного исходника — приём
    /// `panel::panel_render_body`/`panel::fn_body`: щелчки по настоящему
    /// диалогу сюда не доходят (ни отрисовку, ни щелчок прогон не ведёт), а
    /// устройство кода читается и проверяется текстом. Подпись в файле
    /// одна — соседей, как у `Panel::render`/`Work::render`, здесь нет.
    fn ask_before_turning_on_body() -> String {
        const SRC: &str = include_str!("exclusive.rs");
        let sig = "fn ask_before_turning_on(";
        let from = SRC.find(sig).unwrap_or_else(|| panic!("в exclusive.rs нет «{sig}» — сторож остался без предмета"));
        let rest = &SRC[from + sig.len()..];
        let to = rest.find("\n}\n").unwrap_or(rest.len());
        strip_comments(&rest[..to])
    }

    /// Important 3 ревью задачи 5: `assert_eq!(cards, before)` держит
    /// систему типов (`&[Connection]` физически не мутируется), а не
    /// правило «отмена ничего не меняет» — подмена `.on_close(|_, _, _| {})`
    /// на `.on_close(move |_, _, cx| on(cx))` эту пробу не роняет вовсе,
    /// потому что она `ask_before_turning_on` даже не зовёт.
    ///
    /// Эта проба зовёт не функцию (щёлкнуть по диалогу здесь нечем), а
    /// читает её ТЕЛО: в `.on_close(...)` не вправе стоять `on(`/`off(`
    /// — ни один из них, иначе отмена исполняла бы ровно то действие,
    /// которое обязана не исполнять. Парная проверка — не пассажир, а
    /// половина того же утверждения: без неё «в `on_close` нет `on(`/`off(`»
    /// было бы правдой и в версии, где исключение не работает вовсе ни
    /// для кого (оба зова просто стёрты) — асимметрия между «нет в отмене»
    /// и «есть в подтверждении» и есть то, что держит правило.
    #[test]
    fn canceling_the_dialog_never_reaches_the_on_or_off_closures() {
        let body = ask_before_turning_on_body();

        let click_at = body
            .find(".on_click(")
            .unwrap_or_else(|| panic!("в ask_before_turning_on нет .on_click(...) — сторож остался без предмета"));
        let close_at = body
            .find(".on_close(")
            .unwrap_or_else(|| panic!("в ask_before_turning_on нет .on_close(...) — сторож остался без предмета"));
        assert!(click_at < close_at, "порядок в коде поменялся — подтверждение стояло раньше отмены, сторож на это и опирается");

        let click_body = &body[click_at + ".on_click(".len()..close_at];
        let apply_at = body[close_at..]
            .find(".apply(")
            .unwrap_or_else(|| panic!(".apply(...) не найден после .on_close(...) — сторож остался без правой границы"));
        let close_body = &body[close_at + ".on_close(".len()..close_at + apply_at];

        for forbidden in ["on(", "off("] {
            assert!(
                !close_body.contains(forbidden),
                "отмена не вправе звать то, что меняет карточки — а в теле `.on_close(...)` нашлось «{forbidden}»: {close_body}"
            );
        }
        for required in ["on(", "off("] {
            assert!(
                click_body.contains(required),
                "подтверждение обязано звать «{required}», иначе включение с исключением не исполняется вовсе: {click_body}"
            );
        }
    }
}
