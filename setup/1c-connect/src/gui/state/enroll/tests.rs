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

    assert!(e.note_question(Some(&first), t0), "вопрос встал на экран — отметка новая");
    assert!(!e.answers_armed(&first, t0), "вопрос только что встал — ответов ещё нет");
    assert!(!e.note_question(Some(&first), later), "тот же вопрос — отметку трогать нельзя: иначе секунда считалась бы без конца");
    assert!(e.answers_armed(&first, later), "а через `ARM` ответы есть");

    // Сменился вопрос — секунда считается заново, сколько бы ни ждала сама заявка.
    assert!(e.note_question(Some(&second), later), "сменился вопрос — отметка новая");
    assert!(!e.answers_armed(&second, later), "у нового вопроса своя тихая секунда");
    assert!(!e.answers_armed(&first, later), "и прежнему вопросу чужая отметка ответов не даёт");

    // Спрашивать стало нечего — отметка гаснет, иначе следующий вопрос
    // унаследовал бы чужую секунду и встал бы с кнопками сразу.
    assert!(e.note_question(None, later), "вопрос ушёл с экрана — отметку гасим");
    assert!(!e.answers_armed(&second, later + std::time::Duration::from_secs(10)), "погашенная отметка ответов не даёт никому");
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
/// * отметку ставит ПРИХОД вопроса (`save::take_request`, он же `Ev::Enroll`),
///   и потому через `ARM` после прихода ответы уже есть — хотя отрисовки не
///   было ни одной и такт не звали ни разу;
/// * к сроку сущность будит себя САМА (`note_question` заводит таймер), и
///   проверяется это настоящими часами тестового исполнителя
///   (`advance_clock`), а не мерой кадра.
///
/// Сам запрет при этом проверяется первым утверждением и остаётся: экран
/// вопроса встаёт под курсором, и щелчок, начатый по прежней кнопке подвала,
/// не должен достаться чужому ключу (довод целиком — у `ask::ARM`).
#[gpui::test]
async fn answers_arm_exactly_one_second_after_the_question_appears(cx: &mut gpui::TestAppContext) {
    let woken = std::rc::Rc::new(std::cell::Cell::new(false));
    let (request, at_once, after_arm) = cx.update(|cx| {
        crate::gui::state::Journal::install(cx, false);
        let ui = Ui::for_test();
        let request = a_waiting_request(ui.cfg.current());
        cx.set_global(ui);
        Enrollment::install(cx, EnrollmentData::default());

        // Будильник сущности: кадр, который приходит САМ, без такта.
        let entity = cx.global::<Enrollment>().0.clone();
        let flag = woken.clone();
        cx.observe(&entity, move |_, _| flag.set(true)).detach();

        // Вопрос ПРИШЁЛ — ровно той дорогой, какой его приносит `Ev::Enroll`.
        // Приёмник держим живым: отвеченной и брошенной заявки вопрос не
        // показывает вовсе (`Pending::reachable`).
        let (tx, keep) = tokio::sync::oneshot::channel();
        crate::gui::take_request(cx, crate::gui::Pending::new(request.clone(), tx));
        let now = std::time::Instant::now();
        let at_once = enrollment(cx).answers_armed(&request, now);
        let after_arm = enrollment(cx).answers_armed(&request, now + crate::gui::ask::ARM);
        drop(keep);
        (request, at_once, after_arm)
    });

    assert!(!at_once, "вопрос только что встал — ответов ещё нет: {request:?}");
    assert!(after_arm, "ответы обязаны быть через `ARM` после ПРИХОДА вопроса, а не через такт опроса после первого кадра: {request:?}");

    // Часы исполнителя двигаются на `ARM` — и сущность будит себя сама.
    woken.set(false);
    cx.executor().advance_clock(crate::gui::ask::ARM);
    cx.executor().run_until_parked();
    assert!(woken.get(), "к сроку сущность обязана позвать кадр сама — такта, который бы её разбудил, больше нет");
}
