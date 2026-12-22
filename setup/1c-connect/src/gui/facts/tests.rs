use super::*;
// `use gpui_kit::*` в `mod.rs` затаскивает в область имя `test` (атрибут
// `#[gpui::test]`), и глоб перекрывает встроенный. Явный импорт возвращает
// обычный `#[test]`: одиночный импорт сильнее глоба.
use crate::session::State;
use crate::verify;
use common::check::Check;
use core::prelude::v1::test;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

// Обёрток `start_facts_now`/`request_check_now` здесь больше нет: обе помехи
// расчёту (подъём публикации — из сущности связи, работа по агенту — из
// глобала) собирают теперь сами `start_facts`/`request_check`, которым для
// этого и дан `cx` (закон фазы: пишущая берёт `cx`). Чистое правило, по
// которому они решают, живёт отдельно и проверяется на голой сущности —
// `state::facts::tests`, без приложения вовсе.

/// Пошёл новый расчёт — набор на экране остаётся прежним, «Проверяю…» не
/// возвращается (задача 5): такт гоняет этот путь каждые секунды, и
/// сброс на каждый старт превратил бы карточку в мигающую.
#[test]
fn a_recalculation_keeps_the_previous_verdict_on_screen() {
    in_app_with(
        |ui| ui.cfg.current_mut().mode = "local".into(),
        |cx| {
            let gen = readiness(cx).facts_gen;
            apply_facts(cx, gen, vec![Check::pass("база", "есть")]);
            assert!(matches!(readiness(cx).verdict, Verdict::Ready));
            start_facts(cx, Instant::now());
            assert!(matches!(readiness(cx).verdict, Verdict::Ready), "{:?}", readiness(cx).verdict);
        },
    );
}

/// Critical 1 ревью задач 5+6 — живая блокировка: «Проверить» зависало
/// навсегда. Пока держится `LinkData::busy`, такт идёт раз в секунду и каждый
/// раз просит повтор; прежний код в этом случае выбрасывал готовый
/// набор, не ставил отметку полного расчёта и не снимал `LinkData::busy` — то
/// есть карточка стояла на «Проверяю…» вечно, а `gather` ходил к базе
/// без паузы.
#[test]
fn a_set_that_arrives_while_a_repeat_is_pending_is_applied_and_ends_the_chain() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
        },
        |cx| {
            conn_of(cx, |d| d.busy = Some(Busy::Check));
            let gen = start_facts(cx, Instant::now()).expect("расчёт пошёл");
            // Такт при идущем расчёте: второго потока нет, просьба о повторе есть.
            assert!(start_facts(cx, Instant::now()).is_none());
            assert!(readiness(cx).facts_again);

            let again = apply_facts(cx, gen, vec![Check::fail("проект", "не разложен", "install")]);
            assert!(again, "повтор обещан — он и будет, ровно один");
            let f = readiness(cx);
            assert!(matches!(f.verdict, Verdict::NotReady(_)), "готовый набор выброшен: {:?}", f.verdict);
            assert!(f.facts_full_at.is_some(), "отметка полного расчёта не поставлена — такт просил бы повтор вечно");
            assert_eq!(conn(cx).busy, None, "«Проверяю…» не снято — карточка стоит на нём навсегда");

            // Отметка свежая, и следующий такт на том же дешёвом наборе молчит —
            // череда расчётов кончилась сама, без отдельного тормоза.
            let f = readiness(cx);
            let since = Instant::now().saturating_duration_since(f.facts_full_at.unwrap());
            assert!(!needs_full_pass(&f.prev_cheap, &f.prev_cheap, since, true));
            // Операцию ответ расчёта не трогает — её конец объявляет `Ev::Done`.
            conn_of(cx, |d| d.busy = Some(Busy::Project));
            let own = readiness(cx).facts_gen;
            apply_facts(cx, own, Vec::new());
            assert_eq!(conn(cx).busy, Some(Busy::Project));
        },
    );
}

/// Итог «Проверить» и есть вердикт (спека): полный набор в этот момент
/// уже посчитан, первый провал — причина в карточке. Без этой связки
/// живой случай заказчика 2026-10-20 повторяется дословно: точка
/// зелёная, а проверка тут же нашла два провала.
#[test]
fn a_finished_check_becomes_the_verdict() {
    in_app_with(
        |ui| ui.cfg.current_mut().mode = "local".into(),
        |cx| {
            let gen = readiness(cx).facts_gen;
            let checks = vec![
                Check::pass("платформа 1С", "есть"),
                Check::note("комплект на носителе", "FAT32"),
                Check::fail("проект", "/home/dev3/project не разложен", "1c-connect install"),
                Check::fail("Gitea", "не отвечает", "dev1c-setup check"),
            ];
            apply_facts(cx, gen, checks);
            match &readiness(cx).verdict {
                Verdict::NotReady(c) => assert_eq!(c.what, "проект", "первый провал, сведение пропущено"),
                other => panic!("{other:?}"),
            }
            // Проверка прошла — вердикт зелёный, тем же набором.
            apply_facts(cx, gen, vec![Check::pass("платформа 1С", "есть"), Check::note("комплект на носителе", "FAT32")]);
            assert!(matches!(readiness(cx).verdict, Verdict::Ready), "{:?}", readiness(cx).verdict);
            // Пустой набор — «ещё не посчитано», а не прежний («всё хорошо»):
            // прежний вердикт мог быть и `Ready`, и точка осталась бы зелёной
            // при упавшей проверке.
            apply_facts(cx, gen, Vec::new());
            assert!(matches!(readiness(cx).verdict, Verdict::Checking), "{:?}", readiness(cx).verdict);
        },
    );
}

/// Цепочка «Сохранить → публикация → операция» не должна поднимать три
/// пробы подряд и держать точку «занято» минуту: пока поток считает,
/// новое событие только помечает повтор.
#[test]
fn a_second_recompute_waits_for_the_first() {
    in_app(|cx| {
        let gen = start_facts(cx, Instant::now()).expect("первый расчёт идёт сам");
        assert!(readiness(cx).facts_pending);

        assert!(start_facts(cx, Instant::now()).is_none(), "второго потока нет");
        let f = readiness(cx);
        assert!(f.facts_again, "повтор помечен");
        assert_eq!(f.facts_gen, gen, "поколение не трогаем — считает всё тот же поток");

        // Возврат потока: ровно один пересчёт, и ответ про старую почву не применён.
        assert!(apply_facts(cx, gen, Vec::new()), "по возврату — пересчитать");
        let f = readiness(cx);
        assert!(!f.facts_pending && !f.facts_again);
        assert_eq!(start_facts(cx, Instant::now()), Some(gen + 1));
    });
}

/// Добавлено управляющим после ревью задач 3+4 (задача 6): «Проверить»
/// не плодит второй поход к базе, пока такт (или прежняя кнопка) уже
/// считает — защёлка одна на обоих. Кнопка не отказывает молча: она
/// помечает повтор (`facts_again`, та же отметка, что у такта) и
/// просит себе громкий показ (`check_requested`), который переживёт
/// чужой, отброшенный ответ.
#[test]
fn the_check_button_does_not_race_the_tick() {
    in_app(|cx| {
        let gen = start_facts(cx, Instant::now()).expect("такт начал расчёт первым");
        assert!(readiness(cx).facts_pending);

        assert!(request_check(cx, Instant::now()).is_none(), "кнопка пошла в базу вторым потоком");
        let f = readiness(cx);
        assert!(f.facts_again, "повтор помечен — тем же флагом, что у такта");
        assert!(f.check_requested, "и громкий показ достанется ему");

        // Чужой (тактовый) ответ вернулся — он отброшен (`again`), но
        // отметка кнопки переживает чужой итог: громкий показ не потерян.
        assert!(apply_facts(cx, gen, vec![Check::pass("база", "есть")]));
        assert!(readiness(cx).check_requested, "отметка кнопки не съедена чужим ответом");
    });
}

/// Important 4 ревью задач 5+6: на потоке окна такт НЕ СЧИТАЕТ НИЧЕГО —
/// он только решает по отметкам времени, пора ли, и заводит поток. Прежний
/// такт звал на потоке окна `verify::cheap` и `configurator_count`:
/// 0,6–0,8 с и пять подпроцессов, ровно когда человек смотрит на карточку.
#[test]
fn the_window_thread_tick_only_raises_the_latch() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
        },
        |cx| {
            // Сущность готовности рождается уже в приложении, поэтому своя
            // почва ставится здесь, а не в `prepare` (см. `in_app_with`).
            readiness_of(cx, |f| {
                f.sessions = Some(3);
                f.prev_cheap = vec![Check::pass("в базе открыт сеанс", "нет")];
            });
            // Защёлка СВОБОДНА, и такт правда доходит до конца (Important 3 ревью
            // круга 2): прежняя версия входила с `cheap_pending = true` и выходила
            // на собственном страже, так что все четыре `assert` были истинны
            // тривиально — верни `verify::cheap` на поток окна после стража, и
            // тест бы не заметил. Поток `spawn_cheap` до `Ui` не дотягивается, он
            // шлёт `Ev`, поэтому смотреть сразу после возврата можно без гонки.
            assert!(!readiness(cx).cheap_pending, "защёлка должна быть свободна — иначе тест идёт по раннему возврату");
            tick_facts(cx, Instant::now(), true);
            let f = readiness(cx);
            assert!(f.cheap_pending, "такт не завёл потока — тест проверяет не то");
            assert_eq!(f.sessions, Some(3), "такт посчитал сеансы на потоке окна");
            assert_eq!(f.prev_cheap.len(), 1, "такт посчитал дешёвый набор на потоке окна");
            assert!(f.cheap_at.is_none(), "такт отметил дешёвый набор, которого не считал");
            assert!(!f.facts_again && !f.facts_pending, "такт сам полез за дорогими фактами");

            // Пока поток не ответил, второго такт не заводит.
            let before = f.facts_gen;
            tick_facts(cx, Instant::now(), true);
            assert_eq!(readiness(cx).facts_gen, before);

            // Выключено — не считается ничего, и поток не заводится (спека).
            readiness_of(cx, |f| f.cheap_pending = false);
            cx.global::<Ui>().enabled.store(false, Ordering::Relaxed);
            tick_facts(cx, Instant::now(), true);
            assert!(!readiness(cx).cheap_pending, "при выключенном обслуживании такт всё равно пошёл считать");
        },
    );
}

/// Important 8 ревью задач 5+6: проводка такта (Critical 1 и 3 живут
/// именно в ней) не была покрыта вовсе. Ответ дешёвого потока обязан
/// отпустить свою защёлку, не обогнать идущий расчёт, не позвать замок,
/// не терять изменение (Minor 11) и ничего не считать при выключенном
/// обслуживании.
#[test]
fn a_cheap_answer_asks_for_the_expensive_pass_without_overtaking_it() {
    let free = vec![Check::pass("в базе открыт сеанс", "нет")];
    let fresh = free.clone();
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
        },
        |cx| {
            conn_of(cx, |d| d.gate = None);
            readiness_of(cx, |f| {
                // Полный расчёт уже идёт: эскалация обязана только попросить добавку.
                f.facts_pending = true;
                f.facts_since = Some(Instant::now());
                f.cheap_pending = true;
            });

            on_cheap(cx, Some(0), Some(fresh.clone()), Instant::now(), true);
            let f = readiness(cx);
            assert!(!f.cheap_pending, "защёлка дешёвого такта не отпущена — такт замолчал бы навсегда");
            assert!(f.facts_again, "первый дешёвый набор не позвал дорогие факты");
            assert!(f.cheap_at.is_some(), "отметка дешёвого набора не поставлена");
            assert_eq!(f.sessions, Some(0));
            // Minor 11: расчёт получил только отметку повтора — прочитанное за ним
            // не запоминаем, иначе изменение пропадёт между тактом и ответом.
            assert!(f.prev_cheap.is_empty(), "дешёвый набор запомнен расчётом, который его не читал");
            assert!(conn(cx).gate.is_none(), "такт позвал холодный замок (Critical 3)");

            // Сменилось число открытых сеансов — повод переспросить базу сам по
            // себе, без всего дешёвого набора: ровно ради этого нужен секундный
            // такт («закрыл Предприятие — через секунду-две позеленело»).
            readiness_of(cx, |f| f.facts_again = false);
            on_cheap(cx, Some(1), None, Instant::now(), true);
            let f = readiness(cx);
            assert!(f.facts_again, "открытое/закрытое «Предприятие» не позвало пересчёт");
            assert_eq!(f.sessions, Some(1));

            // То же число, тот же дешёвый набор и свежая отметка полного расчёта —
            // повода нет, и прочитанное запоминается (сравнивать следующий такт
            // будет с ним).
            readiness_of(cx, |f| {
                f.facts_again = false;
                f.facts_full_at = Some(Instant::now());
                f.prev_cheap = fresh.clone();
            });
            on_cheap(cx, Some(1), Some(fresh.clone()), Instant::now(), true);
            let f = readiness(cx);
            assert!(!f.facts_again, "такт зовёт дорогие факты на каждом тике");
            assert_eq!(f.prev_cheap, fresh);

            // Выключили — ответ потока защёлку отпускает и больше ничего.
            readiness_of(cx, |f| f.cheap_pending = true);
            cx.global::<Ui>().enabled.store(false, Ordering::Relaxed);
            on_cheap(cx, Some(7), Some(Vec::new()), Instant::now(), true);
            let f = readiness(cx);
            assert!(!f.cheap_pending);
            assert!(!f.facts_again, "вердикт считается при выключенном обслуживании");
            assert_eq!(f.sessions, Some(1), "при выключенном обслуживании такт что-то запомнил");
            assert_eq!(f.prev_cheap, fresh);
        },
    );
}

/// Дефект (заказчик 2026-10-21): в строку итога вписали полный путь
/// отчёта, и она перестала помещаться в подвал — на снимке «Проблем: 2.
/// Подробности — отчё…». Итог называет только числа, а путь отчёта
/// уходит отдельной строкой журнала (подсказки у подвала больше нет —
/// слот убран 9.11).
#[test]
fn the_check_status_line_stays_short() {
    for failed in [1usize, 2, 99] {
        let l = check_status(failed);
        assert_eq!((l.kind, l.text.as_str()), (Kind::Fail, format!("Проблем: {failed}").as_str()));
        assert!(!l.text.contains("last-check"), "путь отчёта вернулся в строку итога: {}", l.text);
        assert!(l.text.chars().count() <= 80, "строка итога снова не коротка: {}", l.text);
    }
    let ok = check_status(0);
    assert_eq!((ok.kind, ok.text.as_str()), (Kind::Ok, "Проверка пройдена"));
    assert!(ok.text.chars().count() <= 80, "{}", ok.text);
    // Путь не пропал — он уехал в отдельную строку журнала.
    let report = "/home/dev3/.local/share/dev1c/last-check.txt";
    assert_eq!(report_line(report), Line { kind: Kind::Say, text: format!("Отчёт — {report}") });
}

/// Решение 2 спеки: главная кнопка вкладки «Инструменты» выбирается по ФАКТУ
/// расширения из набора, а не по состоянию операций (`run::status`), и
/// имя факта берётся у того же `verify::EXTENSION`, что печатает отчёт —
/// своего, второго имени у окна нет.
#[test]
fn the_project_button_installs_until_the_extension_is_up_then_exports() {
    let ext = |c: Check| project_primary(&[Check::pass("база", "есть"), c], true);
    // Набора ещё нет — кнопке сказать нечего: «Установить» было бы
    // утверждением о том, чего мы не знаем (Minor 4).
    assert_eq!(project_primary(&[], true), None);
    assert_eq!(project_primary(&[Check::pass("база", "есть")], true), None, "факта расширения нет — утверждать нечего");
    assert_eq!(ext(Check::fail(verify::EXTENSION, "расширения в базе нет", "install")), Some(Which::Install));
    // Расширение стоит — главная кнопка про обмен с git.
    assert_eq!(ext(Check::pass(verify::EXTENSION, "0.4.8")), Some(Which::Export));
    // Занято — не провал: советовать «Установить» человеку, который
    // просто работает в базе, нельзя (STATUS 26).
    assert_eq!(ext(Check::busy(verify::EXTENSION, "сеансов больше не осталось", "закройте «Предприятие»")), Some(Which::Export));
}

/// **Бизнес-пользователю на главной кнопке не предлагают выгрузку.** Замечание владельца 8.12 на живом окне: «хочу создать
/// подключение бизнес пользователя, а он про… выгрузку». Выгрузки у этого профиля нет и в списке действий
/// (`panel::tools_actions`), а главная кнопка жила своей осью — две меры на один вопрос.
///
/// «Установить расширение» остаётся у обоих: без расширения агент не дойдёт до базы ни по каналу, ни с этой машины.
#[test]
fn the_business_profile_gets_the_folder_exchange_on_the_main_button() {
    let ext = |c: Check| project_primary(&[Check::pass("база", "есть"), c], false);
    assert_eq!(ext(Check::fail(verify::EXTENSION, "расширения в базе нет", "install")), Some(Which::Install));
    assert_eq!(ext(Check::pass(verify::EXTENSION, "0.4.8")), Some(Which::Sync));
    assert_eq!(project_primary(&[], false), None, "набора нет — кнопке сказать нечего и в этом профиле");
}

#[test]
fn checks_print_into_the_log_as_facts_with_a_hint_on_its_own_line() {
    let lines = check_lines(&[
        Check::pass("база", "C:\\Bases\\Buh"),
        Check::note("туннель", "не поднят"),
        Check::fail("расширение", "не установлено", "нажмите «Установить»"),
    ]);
    assert_eq!(lines.len(), 4);
    // Значки из текста ушли — их теперь даёт `Kind::mark` при отрисовке.
    assert_eq!(lines[0], Line { kind: Kind::Ok, text: "база: C:\\Bases\\Buh".into() });
    assert_eq!(lines[1], Line { kind: Kind::Say, text: "туннель: не поднят".into() });
    assert_eq!(lines[2], Line { kind: Kind::Fail, text: "расширение: не установлено".into() });
    assert_eq!(lines[3], Line { kind: Kind::Warn, text: "нажмите «Установить»".into() });
    // Пустая подсказка второй строки не добавляет.
    assert_eq!(check_lines(&[Check::fail("а", "б", "")]).len(), 1);
}

/// Critical 2 ревью задач 5+6 — «занято» горело ЗЕЛЁНЫМ. На стенде
/// человек с открытым «Предприятием» видел зелёную точку и «MCP
/// включены», хотя агенту в эту минуту откажут; владелец 25.10:
/// «не должно быть противоречий, когда MCP типа подключены, горит
/// зелёный, а в статусах что-то красным горит». Четыре поверхности —
/// карточка, журнал, подсказка значка и сам значок — обязаны сказать
/// «занято» словами факта, и ни одна из них не зелёная.
#[test]
fn a_busy_verdict_is_never_green_on_any_surface() {
    let now = Instant::now();
    // Пара, которую код правда рождает (Minor 9 ревью круга 2): отказ
    // базы по числу сеансов, словами и советом самой платформы. Прежде
    // тест лепил факт «в базе открыт сеанс» с советом «закройте
    // Предприятие» — такой пары `verify` уже не отдаёт, открытый сеанс
    // стал сведением.
    let cause = crate::onec_error::explain("Превышено количество сеансов").expect("ограничение узнаётся");
    let fact = Check::busy("расширение в базе", cause.what, cause.fix);
    let busy = Verdict::Busy(fact);
    let up = State::Up { since: now };

    // Карточка: точка не зелёная, заголовок — состояние, а не проза.
    let c = panel::card(None, &up, "local", &busy, None, now);
    assert_ne!(c.dot, Dot::Up, "«занято» показано зелёным: {:?}", c.title);
    assert_eq!((c.dot, c.title.as_str()), (Dot::Busy, "Занято"));
    assert_ne!(c.title, "Доступ к 1С включён");

    // Подвал: причина — словами факта.
    let why = panel::reason(&up, &busy, None, Some("15:54")).expect("причина занятости названа");
    assert!(why.starts_with("Занято:"), "{why}");
    assert!(why.contains("расширение в базе") && why.contains(cause.what), "{why}");
    assert!(why.contains(cause.fix), "{why}");

    // Подсказка значка — та же причина, теми же словами.
    let tip = tray_tooltip(None, &up, "local", &busy, None, now);
    assert!(tip.contains("занято") && tip.contains(cause.what), "{tip}");
    assert_ne!(tip, "1c-connect: подключён");

    // Значок: жёлтый «занято», не зелёный. Вердикт приходит параметром — и в
    // пробе, и в окне: `tray_state_now` функция читающая, приложения GPUI ей
    // не нужно (закон фазы).
    let mut ui = Ui::for_test();
    ui.cfg.current_mut().mode = "local".into();
    let mut d = LinkData::new(None);
    d.link = up;
    assert_eq!(tray_state_now(&ui, &d, &crate::gui::EnrollmentData::default(), &busy, now), TrayState::Busy);

    // И журнал про занятость говорит — своими словами, не «не всё готово».
    let line = warn_reason(&busy).expect("журналу есть что сказать");
    assert!(line.starts_with("занято:"), "{line}");
}

/// Important 3 финального ревью ветки: «выключено» протекало двумя
/// дорогами, и обе кончались полным набором ПОСЛЕ выключения — поход в
/// базу, диск, до минуты, плюс `last-check.txt`, если расчёт громкий.
///
/// Сторож один и тот же (`start_full_pass`), и теперь обе дороги идут
/// через него.
#[test]
fn nothing_is_computed_after_the_switch_went_off() {
    // Дорога первая: обещанный повтор в `Ev::Ready`. Повтор просят, пока
    // обслуживание живо; выключают до того, как ответ пришёл.
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
        },
        |cx| {
            let gen = start_facts(cx, Instant::now()).expect("расчёт пошёл");
            assert!(start_facts(cx, Instant::now()).is_none(), "второго потока нет — только просьба о повторе");
            assert!(readiness(cx).facts_again);
            cx.global::<Ui>().enabled.store(false, Ordering::Relaxed);
            let again = apply_facts(cx, gen, vec![Check::fail("проект", "не разложен", "install")]);
            assert!(again, "повтор был обещан — решает о нём не этот тест");
            // Ровно то, что делает `Ev::Ready` на `again`.
            assert!(!start_full_pass(cx), "набор считается после выключения");
            assert!(!readiness(cx).facts_pending, "защёлка взведена — значит поток ушёл в базу");

            // А при живом обслуживании тот же вызов расчёт заводит — значит
            // отказал именно сторож, а не что-то ещё.
            cx.global::<Ui>().enabled.store(true, Ordering::Relaxed);
            assert!(start_full_pass(cx), "сторож держит и включённое обслуживание");
            assert!(readiness(cx).facts_pending);
        },
    );
}

/// Дорога вторая того же Important 3: громкий показ. Нажатие «Проверить»
/// заводило расчёт и при выключенном обслуживании, `apply_facts` набор
/// потом ронял, и окно говорило **«Проверка пройдена»** — на выключенном
/// коннекторе, при отчёте с провалами на диске. Сторож в `run_check`
/// (`serving`) эту дорогу закрывает, но сама ложь убита здесь, в чистом
/// решении: без набора говорить «пройдена» нечем.
#[test]
fn a_loud_show_never_says_passed_without_a_set() {
    // Набора нет — показывать нечего, и это не «пройдена».
    let line = loud_status(&[]);
    assert_eq!((line.kind, line.text.as_str()), (Kind::Warn, CHECK_OFF));
    assert_ne!(line.text, check_status(0).text, "пустой набор объявлен пройденной проверкой");
    // Набор есть — прежний итог, числами.
    assert_eq!(loud_status(&[Check::pass("база", "есть")]).text, "Проверка пройдена");
    assert_eq!(loud_status(&[Check::fail("проект", "не разложен", "install")]).text, "Проблем: 1");
    // Занято — не провал и в итоге тоже (решение владельца 25.10).
    assert_eq!(loud_status(&[Check::busy("в базе открыт сеанс", "сеансов не осталось", "закройте")]).text, "Проверка пройдена");
}

/// Minor 2 ревью задач 7+8: совет в журнале — у любого факта, которому
/// есть что добавить, а не только у провалившегося. У занятого факта
/// («закройте «Предприятие»») он терялся, и человек читал проблему без
/// выхода из неё.
#[test]
fn the_log_keeps_the_hint_of_a_busy_fact_too() {
    let lines = check_lines(&[
        Check::busy("в базе открыт сеанс", "сеансов больше не осталось", "закройте «Предприятие»"),
        // Совет уже вписан в сам `detail` — вторым разом не повторяем
        // (то же правило, по которому склеивает `fact_detail`).
        Check::fail("инструменты комплекта", "в комплекте нет vrunner — скопируйте заново", "скопируйте заново"),
    ]);
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert_eq!(texts[0], "в базе открыт сеанс: сеансов больше не осталось");
    assert_eq!((lines[1].kind, texts[1]), (Kind::Warn, "закройте «Предприятие»"));
    assert_eq!(texts[2], "инструменты комплекта: в комплекте нет vrunner — скопируйте заново");
}

/// Задача 8, решение 6 спеки: обычный расчёт молчит. Строка в журнал идёт
/// только на СМЕНЕ вердикта, и «Проверяю» новостью не бывает — это
/// отсутствие ответа, а не ответ.
#[test]
fn the_journal_speaks_only_when_the_verdict_changes() {
    let bad = Verdict::NotReady(Check::fail("проект", "не разложен", "1c-connect install"));
    let busy = Verdict::Busy(Check::busy("расширение в базе", "сеансов больше не осталось", "закройте «Предприятие»"));
    // То же самое — молчим, сколько бы расчётов ни пришло.
    assert!(verdict_line(&Verdict::Ready, &Verdict::Ready).is_none());
    assert!(verdict_line(&bad, &bad).is_none());
    // «Проверяю» и «выключено» — не новость ни после чего.
    assert!(verdict_line(&bad, &Verdict::Checking).is_none());
    assert!(verdict_line(&Verdict::Ready, &Verdict::Off).is_none());
    // Смена — строка, и словами самого факта.
    let line = verdict_line(&Verdict::Ready, &bad).expect("смена вердикта — строка");
    assert_eq!(line.kind, Kind::Warn);
    assert!(line.text.contains("проект") && line.text.contains("1c-connect install"), "{line:?}");
    // Жёлтое жёлтому не равно: «занято» говорит своими словами.
    let line = verdict_line(&bad, &busy).expect("с поломки на занятость — новость");
    assert!(line.text.starts_with("занято:"), "{line:?}");
    // Зелёное — тоже новость: починивший проблему человек читает об этом.
    let line = verdict_line(&bad, &Verdict::Ready).expect("починилось — новость");
    assert_eq!((line.kind, line.text.as_str()), (Kind::Ok, VERDICT_READY));
    // И сменившаяся ПРИЧИНА при том же состоянии — тоже смена.
    let other = Verdict::NotReady(Check::fail("Gitea", "не отвечает", "dev1c-setup check"));
    assert!(verdict_line(&bad, &other).is_some());

    // Проводка: два одинаковых набора подряд — одна строка, не две.
    // `mode = "local"` обязателен, иначе `serving` ложно (`Ui::for_test`
    // туннельный), набор не применится и тест остался бы зелёным на
    // сломанном коде.
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
        },
        |cx| {
            assert!(serving(cx.global::<Ui>(), conn(cx)), "иначе тест проверяет не то");
            let fact = || vec![Check::fail("проект", "не разложен", "1c-connect install")];
            let gen = readiness(cx).facts_gen;
            let before = journal_lines(cx).len();
            apply_facts(cx, gen, fact());
            assert_eq!(journal_lines(cx).len(), before + 1, "о смене вердикта журнал не сказал");
            apply_facts(cx, gen, fact());
            assert_eq!(journal_lines(cx).len(), before + 1, "тот же вердикт сказан дважды — журнал засыпан");
        },
    );
}

/// Задача 8: бейдж «Проблем: N» держится за ЖИВОЙ набор (`state::FactsData::facts`), а не за снимок последней проверки — правило самого счёта
/// (`problem_count`, занятость не провал) проверяет `readiness::tests`; здесь — что счёт обновляется заявкой `apply_facts`, без
/// всякого нажатия «Проверить», а не застывает на прежнем наборе.
#[test]
fn the_badge_counts_only_bad_facts() {
    let facts = vec![
        Check::pass("база", "C:\\Bases\\Buh"),
        Check::note("комплект на носителе", "FAT32"),
        Check::busy("в базе открыт сеанс", "сеансов больше не осталось", "закройте «Предприятие»"),
        Check::fail("проект", "не разложен", "1c-connect install"),
    ];
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
        },
        |cx| {
            assert!(serving(cx.global::<Ui>(), conn(cx)), "иначе набор не применится и тест проверяет не то");
            let gen = readiness(cx).facts_gen;
            apply_facts(cx, gen, facts);
            assert_eq!(problem_count(&readiness(cx).facts), 1);
            apply_facts(cx, gen, vec![Check::pass("проект", "в порядке")]);
            assert_eq!(problem_count(&readiness(cx).facts), 0, "бейдж держится за снимок, а не за живой набор");
        },
    );
}

/// Minor 10 ревью круга 2: пока набора нет, значок жёлтый (`Dot::Busy` из
/// `panel::card`), а подсказка отдавала «подключён» — зелёное слово под
/// жёлтым значком, та же ложь, что была в Critical 2, только в трее.
/// Спека: «значок в трее жёлтый, подсказка „проверяю“».
#[test]
fn the_tray_says_it_is_checking_while_there_is_no_set_yet() {
    let now = Instant::now();
    let up = State::Up { since: now };
    assert_eq!(tray_tooltip(None, &up, "local", &Verdict::Checking, None, now), "1c-connect: проверяю");
    assert_eq!(panel::card(None, &up, "local", &Verdict::Checking, None, now).dot, Dot::Busy, "значок и подсказка обязаны говорить одно");
    // Посчитано и всё сошлось — прежняя подсказка про связь.
    assert_eq!(tray_tooltip(None, &up, "tunnel", &Verdict::Ready, None, now), "1c-connect: подключён");
    // Режим подсказка спрашивает только ради слова про связь (находка 22):
    // вердикт она показывает в ОБОИХ режимах, и это Critical 1 финального
    // ревью — прежде здесь стояло «в туннельном режиме вердикт не
    // показываем», и это закрепляло дефект: значок желтел по вердикту, а
    // подсказка говорила «подключён».
    let bad = Verdict::NotReady(Check::fail("проект", "не разложен", "1c-connect install"));
    let tip = tray_tooltip(None, &up, "local", &bad, None, now);
    assert_eq!(tip, tray_tooltip(None, &up, "tunnel", &bad, None, now), "вердикт говорится одними словами в обоих режимах");
    assert!(tip.contains("не всё готово") && tip.contains("проект"), "{tip}");
    assert_eq!(tip, format!("1c-connect: {}", warn_reason(&bad).unwrap()), "значок и подсказка переключателя говорят разными словами");
}

/// Important 4 ревью круга 2: отчёт и строки в журнал без нажатия кнопки.
/// Громкость принадлежит нажатию (`check_requested`), и `start_full_pass`
/// обязан её спрашивать: иначе потерянный громкий поток заменялся тихим,
/// тот гасил «Проверяю…», отметку кнопки не снимал, и следующий повтор по
/// любому поводу становился громким — `last-check.txt` и десяток строк
/// журнала человеку, который ничего не нажимал.
///
/// Тот же флаг держит «Проверяю…»: пока нажатие ждёт громкого показа,
/// карточка не мигает.
#[test]
fn loudness_belongs_to_the_press_and_the_card_does_not_blink() {
    fn loudness_of_the_pass(rx: &mut futures::channel::mpsc::UnboundedReceiver<super::Ev>) -> bool {
        loop {
            match futures::executor::block_on(futures::StreamExt::next(rx)).expect("расчёт не ответил") {
                super::Ev::Ready(_, _, loud) => return loud,
                _ => continue,
            }
        }
    }
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
        },
        |cx| {
            readiness_of(cx, |f| f.check_requested = true);
            conn_of(cx, |d| d.busy = Some(Busy::Check));
            let gen = start_facts(cx, Instant::now()).expect("расчёт пошёл");

            // Тихий ответ пришёл, а кнопке ещё должен громкий показ — «Проверяю…»
            // не гаснет, и отметка кнопки цела.
            apply_facts(cx, gen, vec![Check::pass("база", "есть")]);
            assert_eq!(conn(cx).busy, Some(Busy::Check), "карточка мигнула: «Проверяю…» сняли до отчёта");
            let f = readiness(cx);
            assert!(f.check_requested, "отметка кнопки съедена, и отчёт достанется чужому повтору");
            // Но отметка полного расчёта безусловна — цикл рвёт именно она.
            assert!(f.facts_full_at.is_some(), "живая блокировка вернулась");

            // Расчёт, который заводится, пока нажатие не обслужено, — ГРОМКИЙ:
            // отчёт получит он, а не случайный следующий. Громкость видна по
            // `Ev::Ready`, который присылает поток; громкий путь шлёт по дороге
            // ещё и фазу со строками, поэтому ждём именно набор.
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            cx.global_mut::<Ui>().tx = tx;
            assert!(start_full_pass(cx), "повтор не начался");
            assert!(loudness_of_the_pass(&mut rx), "кнопка нажата, а расчёт пошёл тихим — отчёта человек не увидит");
            assert!(cx.global::<Ui>().kit.state_path("last-check.txt").exists(), "громкий расчёт отчёта не написал");
        },
    );

    // А без нажатия — тихий, и отчёта нет: такт человеку журнал не сыплет.
    in_app_with(
        |ui| ui.cfg.current_mut().mode = "local".into(),
        |cx| {
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            cx.global_mut::<Ui>().tx = tx;
            assert!(!readiness(cx).check_requested);
            assert!(start_full_pass(cx), "расчёт по такту не начался");
            assert!(!loudness_of_the_pass(&mut rx), "тихий расчёт попросил громкий показ");
            assert!(!cx.global::<Ui>().kit.state_path("last-check.txt").exists(), "отчёт написан без нажатия кнопки");
        },
    );
}

/// Спека: при выключенном обслуживании вердикт не считается — показывать
/// его негде, а набор стоит до минуты (`verify::SET_DEADLINE`) и
/// поднимает пробу инструментов (на Linux ещё и виртуальный экран).
/// Замок при этом пересчитывается всегда: он решает, доступен ли
/// переключатель (находка S9).
#[test]
fn the_verdict_is_not_computed_while_serving_is_off() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(false, Ordering::Relaxed);
            ui.tray_shown = None;
        },
        |cx| {
            // «Уже считается», чтобы доказательство не подняло настоящий поток
            // фактов: пересчёт тогда только пометит повтор — эта пометка и
            // показывает, дошло ли до расчёта дело.
            readiness_of(cx, |f| {
                f.facts_pending = true;
                f.facts_since = Some(Instant::now());
                f.facts_again = false;
            });
            run_readiness(cx);
            assert!(!readiness(cx).facts_again, "вердикт считается при выключенном обслуживании");
            assert!(cx.global::<Ui>().tray_shown.is_some(), "замок обязан пересчитываться и доезжать до значка всегда");

            // Включили — считается само, отдельного события не нужно.
            cx.global::<Ui>().enabled.store(true, Ordering::Relaxed);
            run_readiness(cx);
            assert!(readiness(cx).facts_again, "обслуживание включено, а пересчёт не пошёл");
        },
    );
}

/// Сторож зависшего расчёта (находка S10) — проводка через `start_facts`/`apply_facts`: правило самого срока (`readiness_lost`)
/// проверяет `readiness::tests`, здесь — что живой поток не заводит второго, а потерянный заводит, и что ответ снимает защёлку и
/// отметку времени, иначе следующий расчёт считал бы себя потерянным с рождения.
#[test]
fn a_lost_readiness_thread_does_not_latch_forever() {
    // Якорь в будущем: на свежей машине `Instant::now() - 5 мин` паникует.
    let now = Instant::now() + Duration::from_secs(3600);
    in_app(|cx| {
        let gen = start_facts(cx, now).expect("первый расчёт идёт сам");
        assert!(start_facts(cx, now + Duration::from_secs(30)).is_none(), "второй поток поверх живого");
        assert_eq!(start_facts(cx, now + READINESS_LOST + Duration::from_secs(1)), Some(gen + 1));
        // Ответ снимает и защёлку, и отметку времени — иначе следующий
        // расчёт считал бы себя потерянным с рождения.
        apply_facts(cx, gen + 1, Vec::new());
        let f = readiness(cx);
        assert!(!f.facts_pending && f.facts_since.is_none());
    });
}

/// Проводка, а не чистая функция (находка S1): вердикт становится
/// известен в `apply_facts`, и оттуда он обязан дойти до значка и до
/// журнала. Раньше `Ev::Ready` звал только перерисовку окна, и
/// установившееся положение дел было «карточка жёлтая, значок зелёный».
#[test]
fn a_verdict_reaches_the_tray_and_the_log() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.tray_shown = None;
        },
        |cx| {
            conn_of(cx, |d| {
                d.link = State::Up { since: Instant::now() };
                // Замок закрыл бы карточку собой (в каталоге теста он заперт), а речь
                // здесь про вердикт.
                d.gate = None;
            });
            let gen = readiness(cx).facts_gen;
            let fail = Check::fail("проект", "/home/dev3/project не разложен", "1c-connect install");

            let log_before = journal_lines(cx).len();
            readiness_of(cx, |f| f.facts_pending = true);
            assert!(!apply_facts(cx, gen, vec![fail.clone()]));
            let shown = cx.global::<Ui>().tray_shown.clone().expect("вердикт не дошёл до значка");
            assert_eq!(shown.state, TrayState::Warn, "значок остался прежним, пока карточка жёлтая");
            // И строкой в журнал: подсказка по наведению — не единственный канал
            // (спека называет три, журнал молчал — находка S3).
            let lines = journal_lines(cx);
            assert_eq!(lines.len(), log_before + 1, "{:?}", &lines[log_before..]);
            let line = lines.last().unwrap();
            assert_eq!(line.kind, Kind::Warn);
            assert!(line.text.contains("/home/dev3/project не разложен"), "{}", line.text);

            // Та же причина во второй раз журнал не засыпает: вердикт
            // пересчитывается по каждому событию.
            readiness_of(cx, |f| f.facts_pending = true);
            apply_facts(cx, gen, vec![fail]);
            let lines = journal_lines(cx);
            assert_eq!(lines.len(), log_before + 1, "{:?}", &lines[log_before..]);

            // А зелёный вердикт доезжает до значка так же.
            readiness_of(cx, |f| f.facts_pending = true);
            apply_facts(cx, gen, vec![Check::pass("проект", "в порядке")]);
            assert_eq!(cx.global::<Ui>().tray_shown.clone().unwrap().state, TrayState::Up);
        },
    );
}

/// Пункт 5 круга 3: `claude_set_with` делает `remove`, потом `add`, и между
/// ними ~7 с, в которые нашей записи в файле нет. Окно теперь живое, и такт
/// в эту щель попадает: `EDITOR_MCP` сказал бы «не настроен ни один
/// установленный агент» сразу после щелчка «включить», значок оранжевеет, а
/// через проход всё само чинится. Лечение — пропуск пересчёта, той же
/// защёлкой, что держит его при живом расчёте.
#[test]
fn the_set_is_not_recomputed_while_an_agent_click_is_in_flight() {
    // Якорь в будущем: на свежей машине `Instant::now() - 90 с` паникует.
    let now = Instant::now() + Duration::from_secs(3600);
    // Через приложение, а не на голой сущности: щелчок живёт в зачислении
    // (`EnrollmentData::agent_clicks`), решение — в `FactsData`, и проверяется
    // здесь ИМЕННО шов между ними (`start_facts` → `agent_clicks_busy`). Собери
    // пробу на одной сущности — и щелчок перестал бы доезжать до решения, а она
    // осталась бы зелёной.
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
        },
        |cx| {
            enroll_of(cx, |e| e.agent_clicks[2] = Some(now));
            assert!(start_facts(cx, now).is_none(), "расчёт пошёл в щель между `remove` и `add`");
            let f = readiness(cx);
            assert!(f.facts_again, "пересчёт не обещан — набор остался бы прежним до медленного такта");
            assert!(!f.facts_pending, "защёлка набора взведена чужой работой");

            // Итог щелчка (`Ev::Agent` → `run_readiness`) отпускает пересчёт; то же
            // делает и срок защёлки, если ответа не будет никогда.
            assert!(start_facts(cx, now + super::AGENT_CLICK_LOST + Duration::from_secs(1)).is_some(), "срок щелчка не отпустил пересчёт");
            readiness_of(cx, |f| f.facts_pending = false);
            enroll_of(cx, |e| e.agent_clicks[2] = None);
            assert!(start_facts(cx, now).is_some(), "ответ щелчка не отпустил пересчёт");
        },
    );
}

/// Снимок владельца 31.10: включил MCP — журнал сказал «не всё готово: порт
/// 8081 не отвечает», а через секунду «всё готово». Обслуживание становится
/// живым сразу, публикацию поднимает свой поток, и такт в эту щель попадал.
/// Лечение — тот же пропуск, что у щелчка агента, с отметкой повтора.
#[test]
fn the_set_is_not_recomputed_while_the_publication_is_being_raised() {
    // Якорь в будущем: на свежей машине `Instant::now() - 60 с` паникует.
    let now = Instant::now() + Duration::from_secs(3600);
    // И тут через приложение, и по тому же доводу, что у щелчка агента выше:
    // отметка подъёма живёт в сущности СВЯЗИ, решение — в сущности
    // ГОТОВНОСТИ, и проверяется шов между ними (`start_facts` достаёт
    // `conn(cx).publishing`).
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
        },
        |cx| {
            conn_of(cx, |d| d.publishing = Some(now));

            assert!(start_facts(cx, now).is_none(), "расчёт пошёл по ещё не поднятому порту публикации");
            let f = readiness(cx);
            assert!(f.facts_again, "пересчёт не обещан — набор остался бы прежним до медленного такта");
            assert!(!f.facts_pending, "защёлка набора взведена чужой работой");

            // Срок отпускает отметку аварийно: поток мог умереть молча (паника
            // события не посылает), и без срока набор не посчитался бы больше ни разу.
            assert!(start_facts(cx, now + super::PUBLISH_LOST + Duration::from_secs(1)).is_some(), "срок подъёма не отпустил пересчёт");
            readiness_of(cx, |f| f.facts_pending = false);

            // Ответ подъёма (`Ev::Publish` → `LinkData::publish_done`) отпускает пересчёт
            // — и снимает отметку только тот подъём, что её поставил.
            conn_of(cx, |d| {
                d.publishing = Some(now);
                d.publish_done(now + Duration::from_secs(1));
            });
            assert!(start_facts(cx, now).is_none(), "чужой запоздавший ответ снял отметку живого подъёма");
            conn_of(cx, |d| {
                d.publishing = Some(now);
                d.publish_done(now);
            });
            assert!(start_facts(cx, now).is_some(), "ответ подъёма не отпустил пересчёт");
        },
    );
}

/// Проводка срока (находка S4): мост спрашивает часы на каждый вызов и
/// после полуночи отказывает всем, а окно смотрело в запомненное и
/// показывало зелёное. Смена состояния лицензии — такое же событие,
/// меняющее почву, и кончается тем же пересчётом.
#[test]
fn a_licence_change_recomputes_readiness() {
    // Запомненное состояние заведомо отличается от настоящего, какое бы
    // оно ни было сегодня.
    let real = crate::licence::state_now();
    let stale = if real == crate::licence::State::Expired { crate::licence::State::Valid } else { crate::licence::State::Expired };
    in_app_with(
        |ui| {
            // Обслуживание включено — иначе пересчёт и не начнётся (S9), и
            // доказательство ниже ничего бы не доказало.
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(true, Ordering::Relaxed);
            ui.tray_shown = None;
        },
        |cx| {
            // Поток фактов в тесте нам не нужен: «уже считается» (и не потеряно,
            // см. `readiness_lost`) заставляет пересчёт только пометить повтор —
            // эта пометка и есть доказательство, что `run_readiness` позвали.
            readiness_of(cx, |f| {
                f.facts_pending = true;
                f.facts_since = Some(Instant::now());
                f.facts_again = false;
            });
            // Запомненное о сроке живёт теперь в сущности журнала: подставляем
            // его туда же, где его читает `note_licence_change`.
            let journal = cx.global::<Journal>().0.clone();
            journal.update(cx, |data, _| data.licence = stale);

            note_licence_change(cx);

            assert_eq!(journal.read(cx).licence, real, "новое состояние срока не запомнено");
            assert!(readiness(cx).facts_again, "смена срока не привела к пересчёту готовности");
            assert!(cx.global::<Ui>().tray_shown.is_some(), "пересчёт не дошёл до значка");
        },
    );
}
