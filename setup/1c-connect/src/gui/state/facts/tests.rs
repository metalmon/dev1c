//! Арифметика группы готовности — без gpui и без окна: ради этого переезд и
//! затевался. Решение «переменилось ли» принимает `FactsData`, а сущность
//! только разносит весть о том, что оно переменилось.
//!
//! Проводка (кто кого зовёт из обработчиков, что доезжает до значка и до
//! журнала) проверяется там же, где и раньше, — `gui::facts::tests`; здесь
//! только те решения, у которых нет ни `cx`, ни `Ui`.

use super::*;
use common::check::Check;
use core::prelude::v1::test;

fn bad() -> Vec<Check> {
    vec![Check::fail("проект", "не разложен", "1c-connect install")]
}

/// Защёлку снимает только ВЛАДЕЛЕЦ — тот расчёт, чьё поколение пришло.
/// Опоздавший ответ потерянного потока отпирал защёлку живого, и следующее
/// событие поднимало вторую пробу инструментов поверх первой (находка N1).
///
/// И обещанный повтор отдаётся ровно один раз: он значит «посчитай ещё раз
/// после», а не «этот ответ не нужен», — но второй ответ его уже не находит.
#[test]
fn only_the_latch_owner_answer_clears_the_latch() {
    let mut f = FactsData::default();
    let now = Instant::now();
    let gen = f.start(None, false, now).expect("первый расчёт идёт сам");

    assert_eq!(f.answer(gen + 1, now), None, "чужое поколение сняло защёлку с живого расчёта");
    assert!(f.facts_pending && f.facts_since.is_some(), "и его отметку времени — сторожу нечем было бы мерить");

    assert_eq!(f.answer(gen, now), Some(false), "повтора никто не просил");
    assert!(!f.facts_pending && f.facts_since.is_none());
    assert!(f.facts_full_at.is_some(), "отметка полного расчёта не поставлена — такт просил бы повтор вечно");
}

/// Отметка повтора достаётся ровно одному ответу: переживи она своё
/// исполнение — такт пошёл бы за дорогими фактами лишний раз.
#[test]
fn a_promised_repeat_is_handed_out_once() {
    let mut f = FactsData::default();
    let now = Instant::now();
    let gen = f.start(None, false, now).expect("первый расчёт идёт сам");
    assert_eq!(f.start(None, false, now), None, "второй поток поверх живого");
    assert!(f.facts_again, "повтор не помечен");

    assert_eq!(f.answer(gen, now), Some(true), "обещанный повтор не отдан");
    // Второй ответ того же поколения защёлку принимает (поколение растит
    // только новый расчёт — так было и до переезда), но повтора в нём уже
    // нет: отметка не переживает своё исполнение, иначе такт пошёл бы за
    // дорогими фактами лишний раз.
    assert_eq!(f.answer(gen, now), Some(false), "отметка повтора пережила своё исполнение");
    assert!(!f.facts_again);
}

/// Набор, вердикт и час — одной записью, и выключенное обслуживание роняет
/// набор ВМЕСТЕ с часом: «проверено в 15:54» там, где показывать нечего, —
/// враньё вдвойне (Minor 3 ревью задач 7+8).
#[test]
fn a_set_applied_while_serving_is_off_keeps_neither_facts_nor_the_hour() {
    let mut f = FactsData::default();
    assert!(matches!(f.show(bad(), true), Verdict::Checking), "прежний вердикт — начальный");
    assert_eq!(f.facts.len(), 1);
    assert!(f.facts_at.is_some(), "набор полный, а часа нет");
    assert!(matches!(f.verdict, Verdict::NotReady(_)), "{:?}", f.verdict);

    // Прежний вердикт возвращается зовущему — по нему он решает, говорить ли о
    // смене в журнал.
    let was = f.show(bad(), false);
    assert!(matches!(was, Verdict::NotReady(_)), "{was:?}");
    assert!(f.facts.is_empty(), "поверхности показывают факты выключенной базы");
    assert!(f.facts_at.is_none(), "«проверено в 15:54» при пустом наборе");
    assert_eq!(f.verdict, Verdict::Off, "{:?}", f.verdict);
}

/// Ронять нечего — кадра не просим: `sync_tray` зовёт этот сброс на КАЖДОМ
/// переходе значка, и безусловный кадр означал бы перерисовку окна на каждом
/// щелчке по чему угодно.
#[test]
fn dropping_an_already_empty_set_asks_for_no_frame() {
    let mut f = FactsData::default();
    assert!(!f.drop_set(), "ронять было нечего, а кадр запрошен");
    f.show(bad(), true);
    assert!(f.drop_set(), "набор был — его сброс это перемена на экране");
    assert!(!f.drop_set(), "второй раз ронять нечего");
    // И одного часа без набора довольно: он тоже уезжает на экран.
    f.facts_at = Some("15:54".into());
    assert!(f.drop_set(), "час остался при пустом наборе, а кадра не попросили");
}

/// Тот же вердикт на месте самого себя кадра не стоит: он пересчитывается на
/// каждом переходе (`sync_tray`), а переходов этих десятки.
#[test]
fn the_same_verdict_twice_asks_for_no_frame() {
    let mut f = FactsData::default();
    assert!(f.set_verdict(Verdict::Ready));
    assert!(!f.set_verdict(Verdict::Ready), "то же самое второй раз кадра не стоит");
    assert!(f.set_verdict(Verdict::Off), "другое состояние — другая точка карточки");
}

/// И те же два факта о комплекте: кит-проход заводится на каждом выключении,
/// и почти всегда привозит ровно то, что уже показано.
#[test]
fn the_same_kit_facts_twice_ask_for_no_frame() {
    let mut f = FactsData::default();
    let kit = vec![Check::pass("комплект", "полон")];
    assert!(f.set_kit_facts(kit.clone()));
    assert!(!f.set_kit_facts(kit), "тот же ответ кита кадра не стоит");
    assert!(f.set_kit_facts(vec![Check::fail("комплект", "нет mcp-1c", "скопируйте заново")]), "другой ответ — другая вкладка");
}

/// Дешёвый такт: второго потока поверх живого нет, а ВЕСЬ дешёвый набор
/// просится только по сроку (`SLOW_OPEN`/`SLOW_HIDDEN`) — иначе секундный такт
/// гонял бы пять подпроцессов каждую секунду.
#[test]
fn the_cheap_tick_raises_one_thread_and_asks_for_the_whole_set_by_deadline() {
    let mut f = FactsData::default();
    let now = Instant::now();
    let slow = Duration::from_secs(30);
    // Ни разу не считали — первый такт обязан посчитать набор целиком.
    assert_eq!(f.begin_cheap(now, slow), Some(true));
    assert_eq!(f.begin_cheap(now, slow), None, "второй поток поверх живого");

    f.cheap_pending = false;
    f.cheap_at = Some(now);
    assert_eq!(f.begin_cheap(now + Duration::from_secs(1), slow), Some(false), "весь набор попросили через секунду");
    f.cheap_pending = false;
    assert_eq!(f.begin_cheap(now + slow, slow), Some(true), "срок вышел, а весь набор не попросили");
}

/// Сменилось число открытых сеансов 1С — повод пойти за дорогими фактами сам
/// по себе: ровно ради этого нужен секундный такт («закрыл Предприятие — через
/// секунду-две позеленело»). Первый ответ сменой не считается: сравнивать не с
/// чем.
#[test]
fn a_changed_session_count_alone_asks_for_the_expensive_pass() {
    let mut f = FactsData::default();
    let now = Instant::now();
    // Свежая отметка полного расчёта — чтобы повода не дал общий срок.
    f.facts_full_at = Some(now);
    assert!(!f.note_cheap(Some(1), None, now, true), "первый ответ — ещё не смена");
    assert_eq!(f.sessions, Some(1));
    assert!(!f.note_cheap(Some(1), None, now, true), "то же число позвало пересчёт");
    assert!(f.note_cheap(Some(0), None, now, true), "закрытое «Предприятие» не позвало пересчёт");
    assert_eq!(f.sessions, Some(0));
    // Ответ без числа (паника в потоке) сменой не считается и памяти не портит.
    assert!(!f.note_cheap(None, None, now, true));
    assert_eq!(f.sessions, Some(0), "незнание записано как число");
}

/// Отметку дешёвого набора ставит только ответ, который ЕГО и привёз: такт,
/// спросивший одно число сеансов, набора не считал, и записать ему эту отметку
/// значило бы отложить весь дешёвый набор ещё на полминуты.
#[test]
fn only_an_answer_carrying_the_whole_cheap_set_marks_it() {
    let mut f = FactsData::default();
    let now = Instant::now();
    f.facts_full_at = Some(now);
    f.note_cheap(Some(1), None, now, true);
    assert!(f.cheap_at.is_none(), "такт отметил дешёвый набор, которого не считал");
    f.note_cheap(Some(1), Some(&[]), now, true);
    assert_eq!(f.cheap_at, Some(now));
}
