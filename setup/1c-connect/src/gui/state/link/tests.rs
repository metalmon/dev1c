//! Арифметика группы связи — без gpui и без окна: ради этого переезд и
//! затевался. Решение «переменилось ли» принимает `LinkData`, а сущность
//! только разносит весть о том, что оно переменилось.

use super::*;
use crate::cfg::CardId;
use crate::peer_out::Flow;
use core::prelude::v1::test;

fn data() -> LinkData {
    LinkData::new(None)
}

/// Часы на экране идут, пока жива карточка хода, — и только тогда.
///
/// **Сюда переехали утверждения снятого `tick_redraw`** (задача 6), и одно из
/// них переехало ИСПРАВЛЕННЫМ. Прежний тест требовал кадра открытому окну в
/// покое и объяснял это так: «минуты в карточке связи всё равно не должны
/// стоять, та считает их сама от `since.elapsed()`». Такого счётчика на экране
/// нет: `panel::card` разбирает поднятую связь как `State::Up { .. }` и
/// `since` не читает нигде, а единственные часы окна — секунды в заголовке
/// карточки хода (`log::progress_text` от `r.started`). Утверждение было
/// неверным, и держалось оно на докстроке, а не на экране; окно в покое
/// кадров больше не просит вовсе.
///
/// Уцелевшие утверждения — те же: идёт операция — кадр нужен; не идёт —
/// не нужен. Признака «окно открыто» в ответе нет и не нужно: такт при
/// закрытом окне идёт раз в полминуты, а кадр у спрятанного окна никому не
/// вреден — рисовать некуда.
#[test]
fn the_clock_runs_only_while_the_progress_card_is_alive() {
    use crate::gui::{Running, Which};
    use common::Phase;
    let mut d = data();
    assert!(!d.clock_runs(), "операции нет — часам на экране неоткуда взяться");
    let now = std::time::Instant::now();
    d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Decompile, seen: now, stale_noted: false });
    assert!(d.clock_runs(), "идёт операция — её секунды обязан двигать такт");
    d.progress = None;
    assert!(!d.clock_runs(), "операция кончилась — опрос прекращается");
}

/// `show` отвечает «переменилось ли», и на том же состоянии отвечает «нет»:
/// кадр на обнуление нуля не нужен — то же правило, что у `JournalData::mark_read`.
#[test]
fn showing_the_same_state_twice_asks_for_no_frame() {
    let mut d = data();
    assert!(d.show(State::Connecting), "первый переход — перемена");
    assert!(!d.show(State::Connecting), "то же самое второй раз кадра не стоит");
    assert!(d.show(State::Off), "обратно — снова перемена");
}

/// Замок сравнивается ПО ПРИЧИНЕ, а не по «заперт/открыт»: причина уезжает в
/// подсказку переключателя и в строку журнала, и смена одной причины на
/// другую (починили платформу, сломался комплект) обязана доехать до экрана.
#[test]
fn a_gate_with_another_reason_is_a_change() {
    let mut d = data();
    assert!(d.set_gate(Some("нет платформы".into())));
    assert!(!d.set_gate(Some("нет платформы".into())), "та же причина кадра не стоит");
    assert!(d.set_gate(Some("нет комплекта".into())), "другая причина — другая подсказка");
    assert!(d.set_gate(None), "замок отпёрся — переключатель отпирается");
}

/// Поколение растёт и ВОЗВРАЩАЕТСЯ: замыкание `Ev::Link` обязано нести ровно
/// то значение, которое поле приняло, иначе первое же событие нового сеанса
/// отбросится как чужое. Это и есть механизм, разнесённый прежде по двум
/// файлам.
#[test]
fn a_new_generation_is_handed_to_the_one_who_starts_the_session() {
    let mut d = data();
    assert_eq!(d.session_gen, 0);
    assert_eq!(d.next_gen(), 1, "заводящему сеанс отдано то же, что легло в поле");
    assert_eq!(d.session_gen, 1);
    assert_eq!(d.next_gen(), 2);
}

/// Отказ bind — знание о СЕБЕ, и живёт оно отдельно от показанного состояния:
/// `Retrying`/`Connecting`/`Off` его не трогают вовсе, снимает его только
/// поднявшийся сеанс.
#[test]
fn only_a_risen_session_clears_the_bind_failure() {
    let mut d = data();
    d.note_bind(&State::Failed("порт 8080 занят".into()));
    assert_eq!(d.bind_failed.as_deref(), Some("порт 8080 занят"));
    d.note_bind(&State::Retrying("ещё раз".into()));
    assert_eq!(d.bind_failed.as_deref(), Some("порт 8080 занят"), "переподключение об отказе ничего не знает");
    d.note_bind(&State::Off);
    assert_eq!(d.bind_failed.as_deref(), Some("порт 8080 занят"), "«отключено» отказа не снимает — порт мог остаться занятым");
    d.note_bind(&State::Up { since: Instant::now() });
    assert!(d.bind_failed.is_none(), "порты заняли мы — отказа больше нет");
}

/// Поток карточки: та же запись второй раз кадра не стоит, а снятие
/// несуществующей — тем более. Иначе `Ev::Flow` звал бы кадр на каждый круг
/// переподключения, который ничего не переменил.
#[test]
fn the_same_flow_twice_asks_for_no_frame() {
    let mut d = data();
    let card = CardId::from_name("Ромашка");
    assert!(d.set_flow(card.clone(), Some(Flow::Calling)));
    assert!(!d.set_flow(card.clone(), Some(Flow::Calling)), "тот же поток второй раз");
    assert!(d.set_flow(card.clone(), Some(Flow::Up)), "другая жизнь потока — другое слово в строке");
    assert!(d.set_flow(card.clone(), None), "поток кончился");
    assert!(!d.set_flow(card.clone(), None), "снимать было нечего");
    assert!(d.flows.is_empty());
}

/// Отметку публикации снимает только тот подъём, что её поставил: ответ
/// прежнего потока (а он приходит и после отмены, и после отказа) не вправе
/// отпустить отметку живого.
#[test]
fn only_its_own_answer_releases_the_publication_mark() {
    let mut d = data();
    let mine = Instant::now();
    let stranger = mine + std::time::Duration::from_secs(1);
    d.publishing = Some(mine);
    assert!(!d.publish_done(stranger), "чужой ответ отметку не трогает");
    assert_eq!(d.publishing, Some(mine));
    assert!(d.publish_done(mine));
    assert!(d.publishing.is_none());
    assert!(!d.publish_done(mine), "снимать второй раз нечего");
}
