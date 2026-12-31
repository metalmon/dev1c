use super::*;
use crate::gui::Ui;

/// Заявка по ТЕКУЩЕЙ карточке — та, которую вопрос и показывает
/// (`panel::asking_now` берёт первую живую).
fn a_waiting_request(card: &crate::cfg::Connection) -> Request {
    Request {
        who: crate::enroll::Who::Peer(iroh::SecretKey::from_bytes(&[7u8; 32]).public()),
        about: crate::enroll::About::Card {
            card: card.id().clone(),
            card_name: card.name.clone(),
            base: crate::wire::BaseFields { base_id: card.id().on_wire(), base_name: "Бухгалтерия".into(), write: true },
            says_name: "Заказчик".into(),
        },
    }
}

/// **Опрос гостевой двери зовёт кадр ровно на перемену — и перестановка живых
/// переменой не считается.**
///
/// Дверь поднимает поток узла, и спросить её можно только опросом (довод
/// целиком — у `entry_shown`); такт идёт раз в секунду, так что цена ложной
/// «перемены» — кадр в секунду на пустом месте. А живых приносит
/// `Channels::live_peers` из `HashMap::keys`, и порядка тот не обещает вовсе:
/// сравни список как есть — и те же два гостя считались бы переменой на каждом
/// такте (мелочь первого круга ревью задачи 6).
#[test]
fn the_guest_entry_asks_a_frame_on_a_change_and_not_on_a_reshuffle() {
    let key = |n: u8| iroh::SecretKey::from_bytes(&[n; 32]).public();
    let mut e = EnrollmentData::default();

    assert!(e.note_guest_entry(None, Vec::new()), "первый ответ — перемена: до него не показывали ничего");
    assert!(!e.note_guest_entry(None, Vec::new()), "та же пустая дверь второй раз кадра не стоит");

    // Дверь встала и принесла код — его человек и ждёт, нажав «Пустить агента».
    assert!(e.note_guest_entry(Some("код".into()), Vec::new()), "вставшая дверь — перемена: в карточке появился код");
    assert!(!e.note_guest_entry(Some("код".into()), Vec::new()), "та же дверь второй раз — не перемена");

    // Двое разговаривают; их порядок приходит из `HashMap` и ничего не значит.
    assert!(e.note_guest_entry(Some("код".into()), vec![key(1), key(2)]), "гости пришли — перемена");
    assert!(
        !e.note_guest_entry(Some("код".into()), vec![key(2), key(1)]),
        "те же двое в другом порядке — не перемена: иначе такт давал бы кадр каждую секунду"
    );
    assert!(e.note_guest_entry(Some("код".into()), vec![key(1)]), "один ушёл — перемена");
}

/// **Смена вопроса на экране заводит секунду без ответов заново** — вторая
/// находка проверки безопасности на работу 8.12.
///
/// Прежняя мера считала возраст ЗАЯВКИ, и защищала она только первый случай:
/// человек отвечает на первый вопрос, а второй, пришедший три минуты назад и
/// потому «старый», мгновенно встаёт на то же место — уже с кнопками, под тем
/// же курсором. Очередь из двух заявок — обычное дело, и устроить её может та
/// же сторона, что и стучится.
///
/// Проба переехала сюда из `panel.rs` вместе с самой отметкой: часы заводит
/// приход вопроса, а не отрисовка (задача 5), и живут обе половины — отметка и
/// решение — в `EnrollmentData`. Приложения ей не нужно вовсе, и это и есть то
/// разделение, ради которого переезд затевался.
#[test]
fn a_new_question_starts_its_own_quiet_second() {
    let ui = Ui::for_test();
    let first = a_waiting_request(ui.cfg.current());
    let mut second = a_waiting_request(ui.cfg.current());
    second.who = crate::enroll::Who::Peer(iroh::SecretKey::from_bytes(&[8u8; 32]).public());
    let t0 = std::time::Instant::now();
    let later = t0 + crate::gui::ask::ARM + std::time::Duration::from_secs(1);
    let mut e = EnrollmentData::default();

    // Окно открыто — часы идут с мига прихода: `Some(t0)`.
    assert!(e.note_question(Some(&first), Some(t0)), "вопрос встал на экран — отметка новая");
    assert!(!e.answers_armed(&first, t0), "вопрос только что встал — ответов ещё нет");
    assert!(!e.note_question(Some(&first), Some(later)), "тот же вопрос с идущими часами — трогать нельзя: иначе секунда без конца");
    assert!(e.answers_armed(&first, later), "а через `ARM` ответы есть");

    // Сменился вопрос — секунда считается заново, сколько бы ни ждала сама заявка.
    assert!(e.note_question(Some(&second), Some(later)), "сменился вопрос — отметка новая");
    assert!(!e.answers_armed(&second, later), "у нового вопроса своя тихая секунда");
    assert!(!e.answers_armed(&first, later), "и прежнему вопросу чужая отметка ответов не даёт");

    // Спрашивать стало нечего — отметка гаснет, иначе следующий вопрос
    // унаследовал бы чужую секунду и встал бы с кнопками сразу.
    assert!(e.note_question(None, Some(later)), "вопрос ушёл с экрана — отметку гасим");
    assert!(!e.answers_armed(&second, later + std::time::Duration::from_secs(10)), "погашенная отметка ответов не даёт никому");
}

/// **Тихая секунда отсчитывается от мига, когда вопрос СТАЛ ВИДЕН, а не от
/// прихода заявки** — находка автоматического разбора безопасности на первый
/// круг правок задачи 5.
///
/// Окно — треевый флайаут, и обычное его состояние СПРЯТАННОЕ: заявка приходит,
/// когда окна нет. Отсчитывай секунду от прихода — человек, открывший окно через
/// минуту, получил бы экран вопроса под курсором уже со взведёнными кнопками,
/// то есть защита снялась бы ровно в том случае, ради которого построена: окно
/// встаёт ПОД УКАЗАТЕЛЕМ, и щелчок, начатый по значку в трее, достался бы кнопке
/// «Разрешить».
///
/// Прежнее кривое устройство (отметку ставила отрисовка) держало это случайно:
/// первый кадр и есть видимость. Убрав запись из отрисовки, привязку к видимости
/// надо было назвать словами — вот она.
///
/// Проверяется здесь ПРАВИЛО, на голой сущности и без приложения; что правило
/// это и правда соединено с окном, стережёт проба ниже
/// (`answers_arm_exactly_one_second_after_the_question_appears`, вторая её
/// половина — по устройству `show_window`).
#[test]
fn the_quiet_second_counts_from_the_moment_the_question_became_visible() {
    let ui = Ui::for_test();
    let r = a_waiting_request(ui.cfg.current());
    let came = std::time::Instant::now();
    let minute_later = came + std::time::Duration::from_secs(60);
    let mut e = EnrollmentData::default();

    // Заявка пришла при СПРЯТАННОМ окне: отметка есть, часов нет.
    assert!(e.note_question(Some(&r), None), "отметку ставит приход — и ставит её даже без окна");
    assert!(!e.answers_armed(&r, came), "часам не от чего идти: человек вопроса не видел");
    assert!(
        !e.answers_armed(&r, minute_later),
        "и через минуту ответов нет — иначе экран встал бы под курсором уже со взведёнными кнопками"
    );

    // Окно открылось — вот теперь вопрос ВИДЕН, и секунда пошла отсюда.
    assert!(e.question_became_visible(minute_later), "окно открылось — часы пущены");
    assert!(!e.answers_armed(&r, minute_later), "вопрос стал виден только что — ответов ещё нет");
    assert!(e.answers_armed(&r, minute_later + crate::gui::ask::ARM), "а ровно через `ARM` после ПОЯВЛЕНИЯ — есть");

    // Спрятали и открыли снова — та же опасность, и часы заново: каждое
    // появление флайаута встаёт под курсором.
    let again = minute_later + std::time::Duration::from_secs(300);
    assert!(e.question_became_visible(again), "каждое появление окна пускает часы заново");
    assert!(!e.answers_armed(&r, again), "открыли снова — секунда считается снова");
    assert!(e.answers_armed(&r, again + crate::gui::ask::ARM));

    // А пускать часы нечему, когда вопроса нет вовсе.
    let mut empty = EnrollmentData::default();
    assert!(!empty.question_became_visible(again), "вопроса нет — пускать нечего");
}

/// **Ответы появляются ровно через `ask::ARM` после ПОЯВЛЕНИЯ вопроса, а не
/// через такт опроса после него.**
///
/// Это второй из двух названных владельцем багов: «при запросе подключения
/// кнопка разрешить не сразу отображается — окно „вас просят разрешить“ есть, а
/// кнопки нет». Разгадка в том, что часы заводила ОТРИСОВКА (`panel.rs` писал
/// `question_shown` прямо в `render`), а запрет снимал опрос раз в секунду
/// (`panel::question_arming` в `tick`): секунда начиналась с первого кадра, а
/// кончалась тактом — выходила секунда-две и непредсказуемо.
///
/// Проба держит обе половины обещания:
///
/// * часы пускает ПОЯВЛЕНИЕ вопроса, и потому ровно через `ARM` после него
///   ответы уже есть — хотя отрисовки не было ни одной и такт не звали ни разу.
///   Заявка при этом приходит при СПРЯТАННОМ окне (в пробе `Ui::window` пусто,
///   как и в трее), и до появления окна ответов нет вовсе;
/// * к сроку сущность будит себя САМА (`question_became_visible` заводит
///   будильник), и проверяется это настоящими часами тестового исполнителя
///   (`advance_clock`), а не мерой кадра.
///
/// Сам запрет при этом проверяется первыми утверждениями и остаётся: экран
/// вопроса встаёт под курсором, и щелчок, начатый по прежней кнопке подвала или
/// по значку в трее, не должен достаться чужому ключу (довод целиком — у
/// `ask::ARM`).
#[gpui::test]
async fn answers_arm_exactly_one_second_after_the_question_appears(cx: &mut gpui::TestAppContext) {
    let woken = std::rc::Rc::new(std::cell::Cell::new(false));
    let (request, hidden, at_once, after_arm) = cx.update(|cx| {
        crate::gui::state::Journal::install(cx, false);
        let ui = Ui::for_test();
        let request = a_waiting_request(ui.cfg.current());
        cx.set_global(ui);
        Enrollment::install(cx, EnrollmentData::default());
        // Вид — рядом: строка журнала об исходе спрашивает у него открытую
        // вкладку (задача 6).
        crate::gui::state::View::install(cx);

        // Будильник сущности: кадр, который приходит САМ, без такта.
        let entity = cx.global::<Enrollment>().0.clone();
        let flag = woken.clone();
        cx.observe(&entity, move |_, _| flag.set(true)).detach();

        // Вопрос ПРИШЁЛ — ровно той дорогой, какой его приносит `Ev::Enroll`, и
        // пришёл при спрятанном окне. Приёмник держим живым: отвеченной и
        // брошенной заявки вопрос не показывает вовсе (`Pending::reachable`).
        let (tx, keep) = tokio::sync::oneshot::channel();
        crate::gui::take_request(cx, crate::gui::Pending::new(request.clone(), tx));
        let came = std::time::Instant::now();
        // Минута в трее: часам идти не от чего — человек вопроса не видел.
        let hidden = enrollment(cx).answers_armed(&request, came + std::time::Duration::from_secs(60));

        // Окно открылось — тем же зовом, каким его открывает `show_window`.
        let seen = std::time::Instant::now();
        crate::gui::state::enroll::question_became_visible(cx, seen);
        let at_once = enrollment(cx).answers_armed(&request, seen);
        let after_arm = enrollment(cx).answers_armed(&request, seen + crate::gui::ask::ARM);
        drop(keep);
        (request, hidden, at_once, after_arm)
    });

    assert!(!hidden, "заявка ждала в трее минуту — часам идти не от чего, ответов нет: {request:?}");
    assert!(!at_once, "вопрос стал виден только что — ответов ещё нет: {request:?}");
    assert!(after_arm, "ответы обязаны быть через `ARM` после ПОЯВЛЕНИЯ вопроса, а не через такт опроса после первого кадра: {request:?}");

    // Часы исполнителя двигаются на `ARM` — и сущность будит себя сама.
    woken.set(false);
    cx.executor().advance_clock(crate::gui::ask::ARM);
    cx.executor().run_until_parked();
    assert!(woken.get(), "к сроку сущность обязана позвать кадр сама — такта, который бы её разбудил, больше нет");

    // **А что часы пускает именно ПОЯВЛЕНИЕ ОКНА — устройством**: настоящего
    // окна в прогоне нет (`show_window` открывает флайаут рабочего стола), и
    // проверить это живьём нечем. Тем же приёмом стоят сторожа проводки в
    // `panel.rs` и сторож состава рядом.
    //
    // `include_str!`, а не рантайм-чтение по `CARGO_MANIFEST_DIR` (Minor,
    // ревью круга 2 задачи 2 плана «Окно в okta-ui»): рантайм-чтение молча
    // зеленеет, если дерева исходников рядом с бинарником нет (прогон
    // копией) — сторож тогда не проверяет вообще ничего, а выглядит
    // проверяющим. Вкомпилированная строка такого отказа не знает — соседи
    // (`window.rs`, `panel.rs`) берут именно её.
    let body = include_str!("../../window.rs").split_once("pub fn show_window").expect("объявление `show_window` на месте").1;
    let body = body.split_once("\n}\n").map_or(body, |(inside, _)| inside);
    assert!(
        body.contains("question_became_visible(cx,"),
        "часы тихой секунды пускает появление окна — выброси этот зов, и вопрос из трея встанет под курсором с кнопками: {body}"
    );
}

/// **Свернули — часы ГАСНУТ, а не просто стоят: к развороту отсчёт идёт
/// заново, а не донашивает старую отметку.** Находка автоматического разбора
/// безопасности на задачу 2 плана «Окно в okta-ui»: кнопка «свернуть» в
/// полосе заголовка сделала различимыми «окно есть» (`Ui::window` занято) и
/// «человек видит» — до неё они совпадали всегда.
///
/// Довод от противного: не гаси `question_became_hidden` отметку вовсе —
/// вопрос, вставший при ВИДИМОМ окне (часы уже идут), пережил бы
/// сворачивание с той же старой отметкой, и человек, свернувший окно на пять
/// минут и развернувший его снова, застал бы кнопку уже нажимаемой, хотя
/// видит экран только что.
#[test]
fn hiding_the_window_disarms_a_running_clock_and_restoring_starts_it_over() {
    let ui = Ui::for_test();
    let r = a_waiting_request(ui.cfg.current());
    let shown = std::time::Instant::now();
    let mut e = EnrollmentData::default();

    // Вопрос встал, пока окно видно, часы идут давно — ответы уже есть.
    assert!(e.note_question(Some(&r), Some(shown)));
    assert!(e.question_became_visible(shown));
    let long_after = shown + crate::gui::ask::ARM + std::time::Duration::from_secs(300);
    assert!(e.answers_armed(&r, long_after), "часы шли пять минут — ответы взведены");

    // Свернули — часы гаснут немедленно, сколько бы они до этого ни шли.
    assert!(e.question_became_hidden(), "часы были — гасим");
    assert!(!e.answers_armed(&r, long_after), "свёрнутое окно ответов не взводит, хоть часы и шли пять минут до сворачивания");

    // Развернули — секунда считается заново: человек видит экран только с
    // этого мига, а не с того, когда вопрос встал в прошлый раз.
    let restored = long_after + std::time::Duration::from_secs(1);
    assert!(e.question_became_visible(restored), "разворот — новое появление");
    assert!(!e.answers_armed(&r, restored), "развернули только что — ответов ещё нет");
    assert!(e.answers_armed(&r, restored + crate::gui::ask::ARM), "а через ARM после разворота — есть");
}

/// Гасить нечего, когда вопроса нет вовсе либо часы и так не шли (заявка
/// пришла уже при свёрнутом окне) — зеркало `question_became_visible` на
/// пустом вопросе, тем же доводом: холостой зов не должен считаться кадром.
#[test]
fn hiding_without_a_running_clock_is_a_no_op() {
    let mut empty = EnrollmentData::default();
    assert!(!empty.question_became_hidden(), "вопроса нет вовсе — гасить нечего");

    let ui = Ui::for_test();
    let r = a_waiting_request(ui.cfg.current());
    let mut e = EnrollmentData::default();
    assert!(e.note_question(Some(&r), None), "заявка пришла при свёрнутом окне — часов и так не было");
    assert!(!e.question_became_hidden(), "часы не шли — второй раз гасить нечего");
}

/// **`window_visible` — кэш одного факта, и пишут его только эти два метода,
/// безусловно** (Critical ревью круга 1 задачи 2 плана «Окно в okta-ui»):
/// `note_question_on_screen` читает его вместо того, чтобы спрашивать
/// платформу из-под возможно уже идущего обновления окна. Проба держит обе
/// половины: флаг переключается ОБОИМИ методами и переключается ДАЖЕ когда
/// вопроса на экране нет вовсе — иначе `note_question_on_screen` увидела бы
/// устаревшее значение именно тогда, когда вопрос только пришёл (часы и
/// видимость пишутся в РАЗНОЕ время: видимость — всегда, часы — только если
/// есть что взводить).
#[test]
fn becoming_visible_and_hidden_flips_the_cached_flag_unconditionally() {
    let mut e = EnrollmentData::default();
    assert!(!e.window_visible, "окно не видно, пока наблюдатель не сказал обратное");

    e.question_became_visible(std::time::Instant::now());
    assert!(e.window_visible, "наблюдатель сказал «видно»");

    e.question_became_hidden();
    assert!(!e.window_visible, "наблюдатель сказал «не видно»");

    // Пишется безусловно — даже когда вопроса на экране нет вовсе, иначе
    // следующая заявка, пришедшая при уже открытом окне, не узнала бы, что
    // оно видно.
    let mut no_question = EnrollmentData::default();
    assert!(no_question.question_shown.is_none(), "в этой пробе вопроса нет нарочно");
    no_question.question_became_visible(std::time::Instant::now());
    assert!(no_question.window_visible, "видимость пишется независимо от того, есть ли сейчас вопрос");
}

/// **Разворот из свёрнутого обязан ловиться ОДНИМ наблюдателем видимости, а
/// не повторной проверкой `Ui::window.is_some()` на каждом пути отдельно.**
/// Находка автоматического разбора безопасности на задачу 2 плана «Окно в
/// okta-ui»: ранний возврат `show_window` («окно уже открыто — просто
/// поднять») меняет видимость через `activate_window()`, но сам по себе
/// вопроса не знает — поймать перемену обязан наблюдатель, установленный
/// один раз при создании окна, а не каждый вызывающий порознь.
///
/// Проверяется источник, а не живое окно — тем же доводом, что у пробы выше:
/// настоящего окна рабочего стола в прогоне нет.
#[test]
fn restoring_from_minimized_is_caught_by_one_observer_not_a_second_measure() {
    // `include_str!`, а не рантайм-чтение (Minor, ревью круга 2): см. довод
    // у соседней пробы выше.
    let body = include_str!("../../window.rs").split_once("pub fn show_window").expect("объявление `show_window` на месте").1;
    let body = body.split_once("\n}\n").map_or(body, |(inside, _)| inside);
    assert!(
        body.contains("observe_window_visibility"),
        "появление и исчезновение окна обязано ловиться платформенным сигналом видимости, а не нашей догадкой по тому, существует ли окно: {body}"
    );
    assert!(
        body.contains("question_became_hidden(cx)"),
        "свёрнутое окно обязано гасить часы — иначе давняя отметка переживёт сворачивание и взведёт кнопку к развороту: {body}"
    );
}
