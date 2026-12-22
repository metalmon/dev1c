use super::*;
// `use gpui_kit::*` в `mod.rs` затаскивает в область имя `test` (атрибут
// `#[gpui::test]`), и глоб перекрывает встроенный. Явный импорт возвращает
// обычный `#[test]`: одиночный импорт сильнее глоба.
use crate::cfg::cfg_with;
use crate::journal::{self, day_stamp, Stamp, LOG_FILE};
use common::{Event, Phase, Progress};
use core::prelude::v1::test;
use std::time::{Duration, Instant};

#[test]
fn took_prints_seconds_under_a_minute_then_minutes_and_seconds() {
    assert_eq!(took(Duration::from_secs(12)), "12 с");
    assert_eq!(took(Duration::from_secs(72)), "1 мин 12 с");
    assert_eq!(took(Duration::from_secs(0)), "0 с");
}

/// Кнопки окна ведут к тем же четырём операциям, что запрещённые команды
/// (`Which` — ровно `install`/`uninstall`/`export`/`import`), и после
/// срока не начинают работу: `run_op` спрашивает эти ворота первым делом.
/// Пока срок идёт, даже в последний его день, ворота открыты.
#[test]
fn an_expired_licence_refuses_the_window_buttons_that_change_the_machine() {
    let no = op_refusal(crate::licence::State::Expired).expect("после срока операция не начинается");
    assert!(no.kind == Kind::Fail && no.text == crate::licence::REFUSAL, "{no:?}");
    assert!(op_refusal(crate::licence::State::Soon { days: 0 }).is_none());
    assert!(op_refusal(crate::licence::State::Valid).is_none());
}

/// Окно обязано объяснить, что случилось и до какого числа срок был;
/// пока срок идёт — ни строки, журнал не место для пустых напоминаний.
#[test]
fn the_window_explains_an_expired_licence_and_stays_quiet_while_it_runs() {
    let dead = licence_line(crate::licence::State::Expired).expect("истёкший срок — строка в журнале");
    assert!(dead.kind == Kind::Fail && dead.text.contains(&crate::licence::until_text()), "{dead:?}");
    let soon = licence_line(crate::licence::State::Soon { days: 5 }).expect("предупреждение — строка в журнале");
    assert!(soon.kind == Kind::Warn && soon.text.contains('5'), "{soon:?}");
    assert!(licence_line(crate::licence::State::Valid).is_none());
}

#[test]
fn journal_write_writes_the_file_and_not_the_window() {
    in_app(|cx| {
        let kit = cx.global::<Ui>().kit.clone();
        journal::write(&kit, Kind::Say, "рабочая область и угол флайаута: 2560x1397+0+0 → 2168,965");
        let text = std::fs::read_to_string(kit.state_path(LOG_FILE)).unwrap();
        assert!(text.contains("рабочая область и угол флайаута"), "{text:?}");
        // Главное: служебная строка не попала ни в список окна, ни в счётчик
        // непрочитанных — человеку её читать незачем.
        assert!(journal_lines(cx).is_empty(), "{:?}", journal_lines(cx));
        assert_eq!(journal_unread(cx), 0);
        // `note_line` рядом — по-прежнему и в файл, и в окно.
        note_line(cx, Line { kind: Kind::Ok, text: "готово".into() });
        assert_eq!(journal_lines(cx).len(), 1);
    });
}

/// Задача 6 плана «После живого прогона»: замок запуска повторяет то, что
/// человек и так видит на карточке (серая точка, запертый переключатель,
/// причина в его подсказке), а не сообщает находку, — значит, не
/// должен поднимать счётчик непрочитанного раньше первого действия
/// человека (находка владельца 9.11: свежий комплект показывал «Журнал 1»
/// ещё до того, как человек хоть что-то сделал).
#[test]
fn a_fresh_kit_has_nothing_unread_before_the_person_does_anything() {
    in_app(|cx| {
        let why = conn(cx).gate.clone().expect("в каталоге теста замок обязан быть заперт");
        note_line_seen(cx, gate_line(&why, false));
        assert_eq!(journal_unread(cx), 0, "{:?}", journal_lines(cx));
        // Строка всё равно лежит в журнале — почитать её можно, просто не как находку.
        assert_eq!(journal_lines(cx).len(), 1);
    });
}

/// Important 5 ревью всей ветки: бейдж и лента считали по-разному. Счётчик
/// рос на КАЖДУЮ строку, а лента складывает одинаковые подряд в одну запись
/// со счётчиком — пять щелчков по запертому выключателю давали «Журнал 5»
/// при одной строке «… ×5» в ленте. Экран расходился сам с собой.
///
/// Решение ведущего: счётчик растёт по ЗАПИСЯМ ленты. Тест и сверяет два
/// числа друг с другом, а не с литералом: вырежи правку — склеенные повторы
/// насчитают больше, чем лента покажет записей.
#[test]
fn the_unread_badge_counts_feed_entries_not_lines() {
    in_app(|cx| {
        let click = || Line { kind: Kind::Warn, text: "включить нельзя: платформы 1С нет".into() };
        for _ in 0..5 {
            note_line(cx, click());
        }
        // Чужая строка разрывает склейку — дальше считается заново.
        note_line(cx, Line { kind: Kind::Ok, text: "сохранено".into() });
        for _ in 0..3 {
            note_line(cx, click());
        }
        let lines = journal_lines(cx);
        assert_eq!(lines.len(), 9, "строк в журнале столько, сколько положили");
        let shown = entries(&lines, day_stamp()).iter().filter(|e| matches!(e, LogEntry::Row(..))).count();
        assert_eq!(shown, 3, "лента показывает три записи: ×5, «сохранено», ×3");
        assert_eq!(journal_unread(cx), shown, "бейдж обещает ровно столько, сколько человек увидит записей");
    });
}

/// Minor 2 ревью всей ветки: ветвь заголовка операции `count` игнорировала —
/// два одинаковых заголовка подряд склеивались в один молча, и одно событие
/// исчезало с экрана. Лента их склеивает так же, как обычные строки (первая
/// половина теста), значит счётчик у них не декоративный и показ обязан его
/// произнести (вторая половина).
#[test]
fn two_identical_heads_in_a_row_show_their_count() {
    let day = Stamp { year: 2026, month: 11, day: 9, weekday: 0, hour: 9, minute: 0, second: 0 };
    let head = Stamped { line: Line { kind: Kind::Head, text: "Выгрузка · 09:00".into() }, stamp: day };
    let out = entries(&[head.clone(), head.clone()], day);
    assert_eq!(out.len(), 2, "{out:?}");
    assert_eq!(out[1], LogEntry::Row(head, 2), "заголовок склеивается со счётчиком, как любая строка");

    // Счётчик — к названию операции; час справа остаётся часом, без «×2».
    assert_eq!(head_parts("Выгрузка · 09:00", 2), ("Выгрузка ×2".into(), "09:00".into()));
    assert_eq!(head_parts("Выгрузка · 09:00", 1), ("Выгрузка".into(), "09:00".into()), "без повтора счётчик не рисуется");
    // Текст без разделителя (не от `head_line`) не теряется и не выдумывает часа.
    assert_eq!(head_parts("Без часа", 1), ("Без часа".into(), String::new()));
}

#[test]
fn note_line_appends_marks_and_head_lines_to_the_log_file() {
    let text = in_app(|cx| {
        note_line(cx, Line { kind: Kind::Head, text: "— устанавливаю — · 12:34".into() });
        note_line(cx, Line { kind: Kind::Ok, text: "готово".into() });
        std::fs::read_to_string(cx.global::<Ui>().kit.state_path(LOG_FILE)).unwrap()
    });
    // Отметка времени снимается: её метит сама запись (`journal::write`,
    // правка 8.12), и сторожит её свой тест (`journal::tests`) — а здесь речь
    // про значки и пустую строку перед заголовком. Снимается длиной, а не
    // поиском: начертание у отметки одно (`Stamp::ymd_hms`), и знаки её все
    // латинские цифры, так что граница знака совпадает с границей байта.
    let stamped = journal::day_stamp().ymd_hms().len() + 1;
    let body: String = text.lines().map(|l| if l.is_empty() { "\n".to_string() } else { format!("{}\n", &l[stamped..]) }).collect();
    // «Готово» с заглавной: `note_line` поднимает первую букву до записи, и
    // файл журнала говорит ровно то же, что окно. Заголовок раздела
    // начинается с тире — не буква, поднимать нечего.
    assert_eq!(body, "\n— устанавливаю — · 12:34\n✓ Готово\n");
}

/// Начала фраз — с заглавной, но не ценой правды: техническое имя, путь,
/// версия и команда остаются как написаны (владелец 31.10: «либо с большой
/// буквы все начала предложений, либо с маленькой»).
#[test]
fn shown_text_starts_with_a_capital_unless_the_first_word_is_a_technical_name() {
    assert_eq!(capitalized("инструменты комплекта"), "Инструменты комплекта");
    assert_eq!(capitalized("mcp-1c в комплекте"), "mcp-1c в комплекте");
    assert_eq!(capitalized("vrunner-mcp отвечает"), "vrunner-mcp отвечает");
    assert_eq!(capitalized("oscript 2.2.0 из комплекта"), "oscript 2.2.0 из комплекта");
    assert_eq!(capitalized(r"C:\dev1c-connect-kit"), r"C:\dev1c-connect-kit");
    assert_eq!(capitalized("Есть несохранённые изменения"), "Есть несохранённые изменения");
    assert_eq!(capitalized(""), "");
    // Имя проверяется целиком, а не по началу строки: «гитом» — слово, не `git`.
    assert_eq!(capitalized("гитом отправлено"), "Гитом отправлено");
    // Путь и версия — по признаку первого слова, в какой бы фразе ни стояли.
    assert_eq!(capitalized("1.2.3 — версия комплекта"), "1.2.3 — версия комплекта");
    assert_eq!(capitalized("setup.log дописан"), "setup.log дописан");
    // Отпечаток коммита — не слово: «A1b2c3» было бы выдумкой про имя.
    assert_eq!(capitalized("a1b2c3 выгрузка (2 часа назад)"), "a1b2c3 выгрузка (2 часа назад)");
    // Двоеточие в хвосте слова — не путь: «план: …» это начало фразы.
    assert_eq!(capitalized("план: cf_decompile → src"), "План: cf_decompile → src");
    assert_eq!(capitalized("mcp-1c: строка отброшена"), "mcp-1c: строка отброшена");
}

/// Шов: заглавную ставит `note_line` — единственная дорога строки в журнал
/// окна, — а не показ, поэтому и список окна, и `1c-connect.log` несут один
/// текст.
#[test]
fn a_line_arriving_in_the_log_comes_out_with_a_capital() {
    in_app(|cx| {
        note_line(cx, Line { kind: Kind::Warn, text: "признак разрешения не записан".into() });
        assert_eq!(journal_lines(cx)[0].text, "Признак разрешения не записан");
    });
}

#[test]
fn command_and_output_never_reach_the_window() {
    assert_eq!(line_of(&Event::Command("x".into())), None);
    assert_eq!(line_of(&Event::Output { command: "x".into(), text: "y".into() }), None);
    assert_eq!(line_of(&Event::Warn("w".into())), Some(Line { kind: Kind::Warn, text: "w".into() }));
}

// Потолок `LOG_CAP` и счёт непрочитанного уехали отсюда в пробы самой
// сущности (`state::journal::tests`, `the_ceiling_drops_the_oldest_lines` и
// соседи): это арифметика ЖУРНАЛА, и она не просит ни окна, ни `Ui`, ни
// живого приложения GPUI — ровно то разделение, ради которого журнал и стал
// сущностью. Держать здесь вторую меру того же правила значило бы завести
// ту самую пару мер, которой этот дом болеет.

#[test]
fn progress_text_shows_title_and_elapsed() {
    // Anchored an hour into the future: a fresh CI runner can have under
    // an hour of uptime, and `Instant::now() - Duration::from_secs(3725)`
    // panics (underflow) once the subtracted duration outruns it.
    let now = Instant::now() + Duration::from_secs(3600);
    let at = |secs| Running {
        which: Which::Export,
        started: now - Duration::from_secs(secs),
        phase: Phase::Decompile,
        seen: now,
        stale_noted: false,
    };
    let (title, clock) = progress_text(&at(725), now);
    assert_eq!(title, "Выгружаю конфигурацию из 1С");
    assert_eq!(clock, "12:05");
    assert_eq!(progress_text(&at(5), now).1, "0:05");
    assert_eq!(progress_text(&at(65), now).1, "1:05");
    assert_eq!(progress_text(&at(3725), now).1, "1:02:05");
}

#[test]
fn stale_after_five_quiet_minutes() {
    // Same underflow risk as above: anchor `now` well past any real
    // clock value before subtracting minutes from it.
    let now = Instant::now() + Duration::from_secs(3600);
    let fresh =
        Running { which: Which::Export, started: now, phase: Phase::Push, seen: now - Duration::from_secs(299), stale_noted: false };
    assert!(!is_stale(&fresh, now));
    let quiet =
        Running { which: Which::Export, started: now, phase: Phase::Push, seen: now - Duration::from_secs(301), stale_noted: false };
    assert!(is_stale(&quiet, now));
    assert_eq!(stale_text(&quiet, now), "нет новостей 5 мин");
}

#[test]
fn stale_line_fires_once_per_operation() {
    // Карточка не показывает застой (заказчик 2026-10-19) — он уходит в
    // журнал одной строкой `Kind::Warn`, не чаще раза на операцию.
    let now = Instant::now() + Duration::from_secs(3600);
    let mut fresh = Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false };
    assert_eq!(stale_line(&mut fresh, now), None);
    let mut quiet =
        Running { which: Which::Export, started: now, phase: Phase::Push, seen: now - Duration::from_secs(301), stale_noted: false };
    assert_eq!(stale_line(&mut quiet, now), Some(Line { kind: Kind::Warn, text: "нет новостей 5 мин".into() }));
    assert!(quiet.stale_noted);
    // Второй вызов на том же застое — ничего не шлёт.
    assert_eq!(stale_line(&mut quiet, now), None);
}

#[test]
fn a_progress_event_moves_phase_and_seen() {
    let mut d = LinkData::new(None);
    // `on_progress` now takes `now` as a parameter instead of reading
    // the real clock itself: a plain `assert!(r.seen >= old_seen)`
    // against the real clock would hold even if the function never
    // touched `seen` at all, since real time never runs backwards.
    // Anchored, so the `- 10s` below can't underflow a short-lived
    // runner's clock either.
    let now = Instant::now() + Duration::from_secs(3600);
    d.progress = Some(Running {
        which: Which::Export,
        started: now,
        phase: Phase::Decompile,
        seen: now - Duration::from_secs(10),
        stale_noted: false,
    });
    on_progress(&mut d, Progress { phase: Phase::Push, done: None, total: None, note: "x".into() }, now);
    let r = d.progress.as_ref().unwrap();
    assert_eq!(r.phase, Phase::Push);
    assert_eq!(r.seen, now);
    // Вторую половину — «а чем доедет кадр» — стережёт проба ниже, через
    // настоящее событие.
}

/// **Шов `Ev::Progress` → кадр, и он обязан быть под пробой** (находка
/// Important ревью задачи 3). Карточка хода про себя `cx.notify()` НЕ зовёт —
/// и это законно ровно потому, что кадр приходит другим путём: пока операция
/// идёт, его просит такт (спека, «Троттлинг»).
///
/// Здесь — ПЕРВАЯ половина шва: событие кладёт фазу в ЖИВУЮ карточку хода и
/// кадра при этом не просит. Вторая половина — что такт этот кадр правда зовёт
/// — живёт отдельной пробой ниже
/// (`the_tick_asks_a_frame_while_the_progress_card_is_alive`), и зовёт она
/// настоящий `tick`.
///
/// **Почему половины разведены** (Important 1 первого круга ревью задачи 6).
/// Прежняя редакция держала обе в одном утверждении — `assert!(clock_runs())`
/// после события, — и это была тавтология: карточку хода ставит сама проба,
/// `handle` её не гасит, и утверждение было истинно независимо от того, что
/// делает такт. Сними тогда строку `conn_change(cx, |d| d.clock_runs())` из
/// `tick` — секунды на экране замрут, а прогон останется зелёным. Теперь
/// падает: положенная сюда фаза проверяется на самой карточке, а зов кадра —
/// там, где он стоит.
#[test]
fn a_progress_event_puts_the_phase_into_the_live_card_and_asks_no_frame() {
    let now = Instant::now() + Duration::from_secs(3600);
    in_app_with(
        |_| {},
        |cx| {
            conn_of(cx, |d| {
                d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Decompile, seen: now, stale_noted: false })
            });
            super::super::handle(Ev::Progress(Progress { phase: Phase::Push, done: None, total: None, note: "x".into() }), cx);
            // Фаза легла в ту самую карточку, чьи секунды двигает такт: пусти её
            // мимо (в снятый `ui.dirty`, в своё поле, в никуда) — и показывать
            // такту станет нечего.
            let r = conn(cx).progress.as_ref().map(|r| (r.phase, r.started));
            assert_eq!(
                r,
                Some((Phase::Push, now)),
                "фаза обязана лечь в ТУ ЖЕ живую карточку хода: часы её не перезаводятся, и показывать такту нечего, если фаза ушла мимо"
            );
        },
    );
}

/// **Вторая половина шва: кадр карточке хода правда зовёт такт.**
///
/// Сторожится ЗОВОМ, а не значением (Important 1 первого круга ревью задачи 6):
/// проба слушает сущность связи (`cx.observe`) и гоняет настоящий `tick`. Сними
/// из него строку `conn_change(cx, |d| d.clock_runs())` — и первое утверждение
/// падает; это единственная проба в доме, которая вообще зовёт `tick`.
///
/// Обе стороны ответа под пробой, и вторая не для красоты: верни такту
/// безусловный кадр — «перерисовать на всякий случай», каким был снятый
/// `tick_redraw`, — и падёт второе. Ровно от этого фаза и уходила.
// Имя `gpui` здесь неоднозначно: `use super::*` затаскивает его из глоба
// `gpui_kit::*` (та же причина, по которой выше явно импортирован `test`).
// Явный корень возвращает крейт.
#[::gpui::test]
async fn the_tick_asks_a_frame_while_the_progress_card_is_alive(cx: &mut ::gpui::TestAppContext) {
    let woken = std::rc::Rc::new(std::cell::Cell::new(false));
    // Приложение заводится той же дорогой и в том же порядке, что в `launch`:
    // `in_app_with` сюда не годится — она держит весь прогон внутри ОДНОГО
    // обновления, а кадры разносятся на его конце, и «позвал» от «не позвал»
    // внутри неё не отличить.
    cx.update(|cx| {
        crate::gui::state::Journal::install(cx, false);
        let ui = Ui::for_test();
        let link = crate::gui::state::LinkData::new(crate::gate::gate_now(&ui.kit, &ui.cfg));
        cx.set_global(ui);
        crate::gui::state::Link::install(cx, link);
        crate::gui::state::Facts::install(cx);
        crate::gui::state::Enrollment::install(cx, crate::gui::state::EnrollmentData::default());
        crate::gui::state::View::install(cx);
        let entity = cx.global::<crate::gui::state::Link>().0.clone();
        let flag = woken.clone();
        cx.observe(&entity, move |_, _| flag.set(true)).detach();
    });

    // Операции нет — часам на экране неоткуда взяться, и кадра такт не просит.
    // Это и есть снятая перерисовка по сроку: окно в покое больше не рисуется.
    cx.update(super::super::tick);
    assert!(!woken.get(), "в покое такт кадра не просит — перерисовки «на всякий случай» у него больше нет");

    // Карточка хода жива. Ставим её МИМО кадра (`conn_of` зовёт запись без
    // `notify`): иначе сработал бы собственный кадр пробы, а не такт.
    let now = Instant::now();
    cx.update(|cx| {
        conn_of(cx, |d| {
            d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Decompile, seen: now, stale_noted: false })
        });
    });
    woken.set(false);
    cx.update(super::super::tick);
    assert!(woken.get(), "идёт операция — секунды её карточки двигает такт, и кадр обязан позвать он");
}

#[test]
fn a_line_during_an_operation_reaches_the_journal_and_moves_seen() {
    // B1: `Ev::Line` while `progress.is_some()` used to move the line
    // into `r.note` only — `note_line` (the sole caller of
    // `journal::write`) was never reached, so the journal (window and
    // `1c-connect.log`) stayed empty for the whole operation.
    let now = Instant::now() + Duration::from_secs(3600);
    let line = Line { kind: Kind::Say, text: "выгружаю конфигурацию из 1С (cf_decompile → src)".into() };
    in_app_with(
        |_| {},
        |cx| {
            conn_of(cx, |d| {
                d.progress = Some(Running {
                    which: Which::Export,
                    started: now,
                    phase: Phase::Decompile,
                    seen: now - Duration::from_secs(10),
                    stale_noted: false,
                })
            });
            on_line(cx, line, now);
            // Та же строка, и с заглавной: дорога в журнал одна — `note_line`.
            assert_eq!(
                journal_lines(cx).last().map(|s| s.line.clone()),
                Some(Line { kind: Kind::Say, text: "Выгружаю конфигурацию из 1С (cf_decompile → src)".into() })
            );
            let r = conn(cx).progress.as_ref().map(|r| r.seen);
            assert_eq!(r, Some(now));
            // И кадру на эту строку есть кому прийти: пока карточка хода жива,
            // его просит такт (задача 6; прежде здесь стояла отметка
            // `ui.dirty`, которую взводил сам `on_line`).
            assert!(conn(cx).clock_runs());
        },
    );
}

#[test]
fn a_cancelled_done_is_a_warning_not_a_failure() {
    let now = Instant::now();
    in_app_with(
        |_| {},
        |cx| {
            conn_of(cx, |d| {
                d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false })
            });
            let line = conn_of(cx, |d| on_done(d, Some("прервано".into()), true));
            note_line(cx, line.clone());
            // Главное здесь — `Warn`, а не `Fail`. Заглавную ставит `note_line`, для
            // журнала; у самой `line` она не поднимается — и это единственная
            // дорога строки к человеку: `ui.status`, второго её хранилища, больше
            // нет вовсе (Important 3 ревью всей ветки).
            assert_eq!(journal_lines(cx).last().map(|s| s.line.clone()), Some(Line { kind: Kind::Warn, text: "Прервано".into() }));
            assert_eq!(line, Line { kind: Kind::Warn, text: "прервано".into() });
        },
    );
}

#[test]
fn the_httpd_queue_is_named_only_when_there_is_more_than_one_base() {
    // При одной базе очередь не образуется — строка не нужна
    assert_eq!(httpd_queue_note(&cfg_with(&["Buh"])), None);

    // При нескольких базах есть сообщение про задержку
    let note = httpd_queue_note(&cfg_with(&["Buh", "Ромашка"])).expect("сообщение должно быть при двух и более базах");

    // Проверяем смысл: сообщение должно упоминать очередь или задержку,
    // а не ошибку или поломку
    let lower = note.to_lowercase();
    assert!(lower.contains("очереди") || lower.contains("медленнее"), "сообщение должно упоминать очередь или задержку: {note}");
}

/// Лестница владельца 9.11: «Сегодня» → «Вчера» → день недели для остальных
/// дней этой недели → дата для всего, что старше. «Сегодня» теста — суббота,
/// 14 ноября 2026 (придумано для теста, не живые часы): понедельник этой
/// недели — 9 ноября, поэтому среда 11-го ещё внутри недели, а 3 ноября —
/// уже нет.
#[test]
fn the_group_label_climbs_the_ladder() {
    let today = Stamp { year: 2026, month: 11, day: 14, weekday: 5, hour: 0, minute: 0, second: 0 };
    assert_eq!(group_label(today, today), "Сегодня");
    let yesterday = Stamp { year: 2026, month: 11, day: 13, weekday: 4, hour: 0, minute: 0, second: 0 };
    assert_eq!(group_label(yesterday, today), "Вчера");
    // Три дня назад, в пределах этой недели — падеж винительный: «в среду».
    let wednesday = Stamp { year: 2026, month: 11, day: 11, weekday: 2, hour: 0, minute: 0, second: 0 };
    assert_eq!(group_label(wednesday, today), "В среду");
    // Старше этой недели — дата, месяц в родительном падеже.
    let older = Stamp { year: 2026, month: 11, day: 3, weekday: 1, hour: 0, minute: 0, second: 0 };
    assert_eq!(group_label(older, today), "3 ноября");
}

/// Склейка повторов — находка владельца 9.11 на живом снимке: «Режим
/// работы: Локально…» и «base_path — путь к базе» стояли дважды подряд.
/// Одинаковые подряд (один вид, один текст) — одна запись со счётчиком;
/// разделённые чужой строкой — НЕ склеиваются.
#[test]
fn the_same_line_twice_in_a_row_is_one_line_with_a_count() {
    let day = Stamp { year: 2026, month: 11, day: 9, weekday: 0, hour: 9, minute: 0, second: 0 };
    let say = |text: &str| Stamped { line: Line { kind: Kind::Say, text: text.into() }, stamp: day };
    let lines =
        vec![say("Режим работы: Локально"), say("Режим работы: Локально"), say("base_path — путь к базе"), say("base_path — путь к базе")];
    let out = entries(&lines, day);
    // Подпись дня (одна, в начале) + две склеенные записи, каждая с ×2.
    assert_eq!(out.len(), 3, "{out:?}");
    assert!(matches!(&out[0], LogEntry::Caption(_)), "{out:?}");
    assert_eq!(out[1], LogEntry::Row(say("Режим работы: Локально"), 2));
    assert_eq!(out[2], LogEntry::Row(say("base_path — путь к базе"), 2));

    // Та же пара, но разделённая чужой строкой — считается заново, без склейки.
    let interrupted = vec![say("A"), Stamped { line: Line { kind: Kind::Say, text: "B".into() }, stamp: day }, say("A")];
    let out2 = entries(&interrupted, day);
    assert_eq!(out2.len(), 4, "{out2:?}"); // подпись + A + B + A
    assert_eq!(out2[1], LogEntry::Row(say("A"), 1));
    assert_eq!(out2[2], LogEntry::Row(Stamped { line: Line { kind: Kind::Say, text: "B".into() }, stamp: day }, 1));
    assert_eq!(out2[3], LogEntry::Row(say("A"), 1));
}

/// Important 1 ревью всей ветки: время у строки собиралось (`Stamp::hour`,
/// `minute`) и не доходило ни до одного читателя — `LogEntry::Row` стамп не
/// несла, и за день работы все строки стояли под одной подписью «Сегодня»,
/// ничем не отличаясь. Запись ленты обязана нести СВОЁ время, а склеенный
/// повтор — время ПЕРВОГО вхождения: запись стоит в ленте на его месте.
///
/// Тест на чистую часть: отрисовку GPUI тестом не взять, но «несёт ли запись
/// своё время» — можно, и это ровно то, что ломалось.
#[test]
fn a_feed_entry_carries_the_time_of_its_own_line() {
    let at = |hour: u32, minute: u32| Stamp { year: 2026, month: 11, day: 9, weekday: 0, hour, minute, second: 0 };
    let say = |text: &str, stamp: Stamp| Stamped { line: Line { kind: Kind::Say, text: text.into() }, stamp };
    let lines = vec![say("утренняя", at(9, 5)), say("вечерняя", at(21, 40)), say("вечерняя", at(21, 41))];
    let out = entries(&lines, at(23, 0));
    let times: Vec<String> = out
        .iter()
        .filter_map(|e| match e {
            LogEntry::Row(s, _) => Some(s.stamp.hhmm()),
            LogEntry::Caption(_) => None,
        })
        .collect();
    // Две записи: утренняя и склеенная вечерняя ×2 — со временем первой из пары.
    assert_eq!(times, vec!["09:05", "21:40"], "{out:?}");
    assert!(matches!(out.last(), Some(LogEntry::Row(_, 2))), "повтор обязан склеиться: {out:?}");
    // Ведущий нуль — тем же `HH:MM`, каким час печатает `clock()` в заголовке
    // операции: двух начертаний часа на одном экране быть не должно.
    assert_eq!(at(7, 3).hhmm(), "07:03");
}

/// Лента из строк двух дней — подпись у каждого дня, в том числе у первого
/// (не только у смены дня внутри ленты).
#[test]
fn a_group_caption_stands_before_the_first_line_of_its_day() {
    let today = Stamp { year: 2026, month: 11, day: 9, weekday: 0, hour: 0, minute: 0, second: 0 };
    let yesterday = Stamp { year: 2026, month: 11, day: 8, weekday: 6, hour: 0, minute: 0, second: 0 };
    let old = Stamped { line: Line { kind: Kind::Ok, text: "вчерашняя строка".into() }, stamp: yesterday };
    let new = Stamped { line: Line { kind: Kind::Ok, text: "сегодняшняя строка".into() }, stamp: today };
    let out = entries(&[old.clone(), new.clone()], today);
    assert_eq!(
        out,
        vec![LogEntry::Caption("Вчера".into()), LogEntry::Row(old, 1), LogEntry::Caption("Сегодня".into()), LogEntry::Row(new, 1),]
    );
}
