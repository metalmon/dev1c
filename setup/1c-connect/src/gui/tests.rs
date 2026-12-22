use super::*;
// `use gpui_kit::*` в `mod.rs` затаскивает в область имя `test` (атрибут
// `#[gpui::test]`), и глоб перекрывает встроенный. Явный импорт возвращает
// обычный `#[test]`: одиночный импорт сильнее глоба.
// Решение об отказе живёт в `gui::doom` вместе с блокирующим вызовом (закрыто от подмодулей границей видимости, см. шапку `doom`);
// тесту нужны чистая `refusal_road` и её тип, и только они оттуда и отданы.
use super::doom::{refusal_road, RefusalRoad};
use crate::session::State;
use common::check::Check;
use common::Phase;
use core::prelude::v1::test;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn a_fresh_ui_has_not_run_the_readiness_check_yet() {
    // Вердикт уехал в сущность готовности, и начальное его значение — её
    // (`FactsData::default`). Утверждение то же до буквы: «проверяю», а не
    // «всё хорошо», — иначе точка была бы зелёной до первого расчёта.
    let f = FactsData::default();
    assert!(matches!(f.verdict, Verdict::Checking), "{:?}", f.verdict);
}

/// Задача 4: `adopt_cfg` зовётся из `window::reread_and_recheck` на каждый
/// показ окна, и файл на диске к этому моменту мог не измениться ни на байт —
/// тот же нерасшифрованный пароль читается заново. Без метки «уже сказано»
/// (`JournalData::note_undecryptable`) строка сыпалась бы в журнал на каждое открытие
/// окна; эта проверка сторожит именно переход, а не сам текст строки (его
/// сторожат тесты `panel::undecryptable_line`).
#[test]
fn an_undecryptable_password_is_noted_once_per_load_not_per_show() {
    in_app(|cx| {
        let warn_count =
            |cx: &App| journal_lines(cx).iter().filter(|l| l.kind == Kind::Warn && l.text.contains("пользователя базы")).count();

        let mut broken = cx.global::<Ui>().cfg.clone();
        broken.undecryptable = vec![cfg::Undecryptable::new("Buh", "db_password")];

        adopt_cfg(cx, broken.clone());
        assert_eq!(warn_count(cx), 1, "первая загрузка с незакрытым паролем — одна строка");

        // Второй показ перечитывает тот же файл: тот же список, строка не повторяется.
        adopt_cfg(cx, broken.clone());
        assert_eq!(warn_count(cx), 1, "повторный показ того же состояния не добавляет вторую строку");

        // Пароль ввели заново и сохранили — список опустел: молчим, но метку сбрасываем.
        let mut fixed = broken.clone();
        fixed.undecryptable = Vec::new();
        adopt_cfg(cx, fixed);
        assert_eq!(warn_count(cx), 1, "починка не добавляет строку");

        // Испортилось снова (другая машина, другая учётка) — строка возвращается.
        adopt_cfg(cx, broken);
        assert_eq!(warn_count(cx), 2, "новая беда после починки — новая строка");
    });
}

/// Minor ревью задачи 4: список меняется не только «пусто ↔ не пусто» — ко
/// второму полю может добавиться беда, когда первое уже не раз было
/// показано. Сравнение в `adopt_cfg` идёт по всему списку (`Vec<Undecryptable>`
/// целиком через `!=`), и уже поэтому верно, но следующая правка могла бы
/// незаметно сузить его до «список был/не был пуст» — этот тест сторожит
/// именно переход «одно поле → два поля».
#[test]
fn a_second_field_joining_the_list_is_noted_again() {
    in_app(|cx| {
        let warn_count = |cx: &App| {
            journal_lines(cx)
                .iter()
                .filter(|l| l.kind == Kind::Warn && (l.text.contains("пользователя базы") || l.text.contains("базы")))
                .count()
        };

        let mut one = cx.global::<Ui>().cfg.clone();
        one.undecryptable = vec![cfg::Undecryptable::new("Buh", "db_password")];
        adopt_cfg(cx, one);
        assert_eq!(warn_count(cx), 1, "одно поле — одна строка");

        let mut both = cx.global::<Ui>().cfg.clone();
        both.undecryptable = vec![cfg::Undecryptable::new("Buh", "db_password"), cfg::Undecryptable::new("Buh", "db_password")];
        adopt_cfg(cx, both);
        assert_eq!(warn_count(cx), 2, "список стал другим — новая строка, хоть первое поле и было уже сказано");
    });
}

/// Круг исправления 4 задачи 3 (проверка безопасности): `adopt_cfg`
/// толкает перечитанный с диска `Cfg` в живой сеанс КАК ЕСТЬ, даже если в
/// сеансе уже лежало что-то другое (здесь — потолок, подменённый напрямую,
/// мимо обычного пути). Это и есть довод финального решения
/// `gui::tray::apply_access` (поправка ведущего, вторая для этой ветки):
/// второй источник истины для потолка рядом с файлом смысла не имел бы —
/// `adopt_cfg` всё равно откатит его на диск при первом же показе окна.
/// Честный откат, не баг (докстрока `adopt_cfg`): другого источника правды
/// для «перечитать файл» нет.
#[test]
fn adopt_cfg_rolls_back_a_live_only_tightening_to_what_is_on_disk() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            // Потолок — поле МАШИНЫ с 10.11 (докстрока `Cfg::write`): «в файле
            // read_write» значит корневой ключ, а не ключ карточки.
            ui.cfg = ui.cfg.clone().with_access("read_write");
        },
        |cx| {
            // Настоящий `Session` — та же ячейка (`Live`), что и в работающей
            // программе; слушатели ей заводить незачем (`cfg_now`/`update_cfg` не
            // зависят от того, поднялись ли реальные порты).
            //
            // Заводится ЗДЕСЬ, а не в `prepare`: сеанс живёт в сущности связи, а
            // сущности до `App` нет вовсе.
            let (cfg, kit) = {
                let ui = cx.global::<Ui>();
                (ui.cfg.clone(), ui.kit.clone())
            };
            let session = crate::session::start(cfg, kit, Arc::new(|_| {}), |_| {});
            // Живое ужесточение — то же самое, что `apply_access` делает в ветке
            // отказа записи: клон живого `Cfg` с одним подменённым полем.
            session.update_cfg(session.cfg_now().with_access("read_only"));
            assert_eq!(session.cfg_now().access(), "read_only", "вводная: живое ужесточение применилось");
            conn_of(cx, |d| d.session = Some(session));
            // Показ окна перечитывает файл, где `write` всё ещё "read_write" —
            // запись на диск не удалась, файл её не увидел.
            let from_disk = cx.global::<Ui>().cfg.clone();
            adopt_cfg(cx, from_disk);
            let s = conn_of(cx, |d| d.session.take()).expect("сеанс потерян");
            assert_eq!(s.cfg_now().access(), "read_write", "откат на то, что в файле — честный, не баг");
            let _ = s.stop();
        },
    );
}

/// **Правка `toml` руками доезжает до ОТКРЫТОГО окна — и только когда она
/// правда была.**
///
/// `window::show_window` зовёт `reread_and_recheck` на каждый показ, включая
/// ветвь уже открытого окна (там дальше только `activate_window`), а
/// `adopt_cfg` кладёт прочитанное в `ui.cfg`. Поле это живёт в глобале, и
/// кадра у него своего нет (`Ui::cfg`): пока его не позвать руками, человек,
/// поправивший файл при открытом окне и щёлкнувший «Открыть» в значке, видит
/// прежние поля и прежнее имя карточки. Прежде зазор затыкал снятый
/// `tick_redraw`.
///
/// **Обе стороны ответа под пробой, и вторая не для красоты.** Безусловный
/// кадр здесь был бы той же кувалдой в миниатюре: окно перерисовывалось бы на
/// каждый щелчок по значку, ничего не переменив. Закон ветки — кадр ПО ОТВЕТУ
/// «переменилось ли».
///
/// Панель открывается настоящая (`cx.add_window`), и слушаем именно её
/// сущность: журнал и зачисление `adopt_cfg` извещает своими дорогами, и
/// кадр от них был бы не тем, что проверяется.
// Имя `gpui` здесь неоднозначно: `use super::*` тащит его из глоба
// `gpui_kit::*`. Явный корень возвращает крейт — тот же приём, что у пробы
// такта в `gui/log/tests.rs`.
#[::gpui::test]
async fn a_settings_edit_on_disk_reaches_the_open_window_only_when_it_changed(cx: &mut ::gpui::TestAppContext) {
    let woken = std::rc::Rc::new(std::cell::Cell::new(false));
    // Порядок установки — тот же, что в `launch` и в `in_app_with`; сама
    // `in_app_with` сюда не годится: она держит прогон внутри ОДНОГО
    // обновления, а кадры разносятся на его конце (довод целиком — у пробы
    // такта в `gui/log/tests.rs`).
    cx.update(|cx| {
        state::Journal::install(cx, false);
        let ui = Ui::for_test();
        let link = state::LinkData::new(gate_now(&ui.kit, &ui.cfg));
        cx.set_global(ui);
        state::Link::install(cx, link);
        state::Facts::install(cx);
        state::Enrollment::install(cx, state::EnrollmentData::default());
        state::View::install(cx);
        gpui_kit::init(cx);
    });
    let handle = cx.add_window(|window, cx| panel::Panel::new(window, cx));
    cx.update(|cx| {
        let entity = handle.root(cx).expect("панель открытого окна");
        ui_of(cx).panel = Some(entity.clone());
        let flag = woken.clone();
        cx.observe(&entity, move |_, _| flag.set(true)).detach();
    });

    // Щёлкнули по значку, а файл не трогали: перечитанное совпало с тем, что
    // уже лежит в окне, — на экране не меняется ничего, и кадра быть не должно.
    let same = cx.update(|cx| cx.global::<Ui>().cfg.clone());
    cx.update(|cx| adopt_cfg(cx, same));
    assert!(!woken.get(), "настройки не переменились — кадр был бы перерисовкой ни на что");

    // А теперь файл правда поправили руками при открытом окне.
    let mut edited = cx.update(|cx| cx.global::<Ui>().cfg.clone());
    edited.current_mut().base_path = "E:\\bases\\another".into();
    woken.set(false);
    cx.update(|cx| adopt_cfg(cx, edited));
    assert!(woken.get(), "правка с диска обязана доехать до открытого окна кадром: своей сущности у настроек нет");
}

// Тест «итог прошлой операции не держит подвал вечно»
// (`an_operation_result_outlives_the_next_set_but_not_for_long`) убран
// вместе с самими `status`/`status_tip`/`status_at` и `STATUS_LINGER`
// (Important 3 ревью всей ветки): он сторожил срок гашения поля, которого
// экран не читал с 9.11, — то есть был последним читателем мёртвого
// состояния и сам же выдавал его за живое. Ответ человеку идёт строкой
// журнала, и гасить её незачем.

/// Ответ, пришедший уже после того, как обслуживание выключили, не
/// зеленит и не красит карточку своим содержимым: `apply_facts` смотрит
/// `serving` на момент применения, а не на момент старта расчёта.
///
/// `mode = "local"` — обязательно (Important 7 ревью задач 5+6): у
/// `Ui::for_test` режим туннельный и `link = State::Off`, поэтому
/// `serving()` там ложно независимо от `ui.enabled` — тест оставался
/// зелёным и без строки, которую он проверяет. Обратная половина внизу
/// это и сторожит: при поднятом флаге тот же набор применяется.
#[test]
fn a_set_that_arrives_after_the_switch_went_off_is_dropped() {
    let fact = || vec![Check::fail("проект", "не разложен", "install")];
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            ui.enabled.store(false, Ordering::Relaxed);
        },
        |cx| {
            assert!(!serving(cx.global::<Ui>(), conn(cx)), "выключено — иначе тест проверяет не то");
            let gen = readiness(cx).facts_gen;
            apply_facts(cx, gen, fact());
            let f = readiness(cx);
            assert!(matches!(f.verdict, Verdict::Off), "{:?}", f.verdict);
            assert!(f.facts.is_empty());

            // А при поднятом флаге тот же набор доезжает — значит отбросил его
            // именно выключенный переключатель, а не что-то ещё.
            cx.global::<Ui>().enabled.store(true, Ordering::Relaxed);
            assert!(serving(cx.global::<Ui>(), conn(cx)));
            apply_facts(cx, gen, fact());
            let f = readiness(cx);
            assert!(matches!(f.verdict, Verdict::NotReady(_)), "{:?}", f.verdict);
            assert_eq!(f.facts.len(), 1);
        },
    );
}

/// Critical 3 ревью задач 5+6: холодный замок на такт не переезжает
/// (спека, «Решения, принятые мной», п. 5). Защёлкнувшись, он гасит
/// обслуживание и рвёт сеанс — на секундном такте уснувшая флешка с
/// комплектом выключала коннектор под человеком. В каталоге теста замок
/// заперт (ни инструментов, ни платформы), поэтому `refresh_gate` на этом
/// пути сразу виден: `LinkData::gate` стал бы `Some`.
#[test]
fn the_tick_path_never_asks_the_cold_gate() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
            assert!(gate_now(&ui.kit, &ui.cfg).is_some(), "в каталоге теста замок обязан быть заперт");
        },
        |cx| {
            conn_of(cx, |d| d.gate = None);
            // Защёлка СВОБОДНА, и расчёт правда заводится (Important 3 ревью
            // круга 2): прежняя версия входила с занятой защёлкой и выходила на
            // раннем возврате, так что `refresh_gate`, поставленный после
            // проверки защёлки, тест прошёл бы. Поток расчёта до `Ui` не
            // дотягивается — он шлёт `Ev`, — так что смотреть после возврата
            // можно без гонки.
            assert!(!readiness(cx).facts_pending, "защёлка должна быть свободна — иначе тест идёт по раннему возврату");
            assert!(start_full_pass(cx), "расчёт по такту не начался — тест проверяет не то");
            assert!(readiness(cx).facts_pending, "защёлка не взведена");
            assert!(conn(cx).gate.is_none(), "такт позвал замок — он может погасить обслуживание под человеком");
            assert!(cx.global::<Ui>().enabled.load(Ordering::Relaxed), "и он его погасил");

            // А путь событий (включение, «Сохранить», конец операции) замок
            // по-прежнему считает — он остался на своих прежних поводах.
            run_readiness(cx);
            assert!(conn(cx).gate.is_some(), "замок пропал и с событий тоже");
        },
    );
}

/// Поколение набора — та же защита, что у состояния связи
/// (`link_is_current`): набор считается десяток секунд, и ответ прежнего
/// расчёта не должен затереть свежий.
#[test]
fn a_stale_generation_answer_is_dropped() {
    in_app_with(
        |ui| {
            ui.cfg.current_mut().mode = "local".into();
        },
        |cx| {
            readiness_of(cx, |f| {
                f.facts_gen = 2;
                f.facts_pending = true;
            });
            assert!(!apply_facts(cx, 2, vec![Check::fail("Gitea", "не отвечает", "dev1c-setup check")]));
            assert!(matches!(readiness(cx).verdict, Verdict::NotReady(_)), "{:?}", readiness(cx).verdict);

            // Ответ первого поколения приходит позже — вердикт он не трогает.
            // И защёлку тоже: её держит другой, идущий прямо сейчас расчёт, а
            // снять её чужим ответом значило бы пустить вторую пробу инструментов
            // поверх живой (находка N1 повторного ревью).
            readiness_of(cx, |f| {
                f.facts_pending = true;
                f.facts_since = Some(Instant::now());
            });
            assert!(!apply_facts(cx, 1, Vec::new()));
            let f = readiness(cx);
            assert!(matches!(f.verdict, Verdict::NotReady(_)), "{:?}", f.verdict);
            assert!(f.facts_pending, "чужой ответ снял защёлку с живого расчёта");
            assert!(f.facts_since.is_some(), "и отметку времени — сторожу нечем было бы мерить");
            // Ответ владельца снимает и то, и другое.
            assert!(!apply_facts(cx, 2, Vec::new()));
            let f = readiness(cx);
            assert!(!f.facts_pending && f.facts_since.is_none());
        },
    );
}

/// **Чего этот сторож НЕ обещает — читать первым.** Что в блокирующее сообщение ОС есть одна дорога, держит не он, а правила
/// видимости: `fatal` приватна внутри `mod doom`, и ни `gui`, ни один из одиннадцати его подмодулей её не видит — зов оттуда просто
/// не компилируется. Так закрыта находка ревью круга 2: прежний сторож читал `include_str!("mod.rs")`, один файл, а `fatal` была
/// приватной в `gui` и видной всем потомкам, и строка `super::fatal` в `gui/window.rs` компилировалась при зелёном сторже. Имя у
/// теста прежде обещало больше, чем он проверял, — а это тот же разряд лгущих утверждений, за которым мы и охотимся.
///
/// Что он проверяет на самом деле, и зачем это нужно отдельно от компилятора: внутри `doom`, где `fatal` ВИДНА, зов у неё один и
/// стоит он за решением — с тем самым аргументом. Компилятор ни того, ни другого не держит: второй зов внутри модуля законен, а
/// `refusal_road(true, kit)` вместо факта машины законен тем более, и обе правки естественны («у окна же человек!»). Это подпорка
/// на один модуль, а не обещание на всю программу.
///
/// Чего он не ловит и не может: блокирующий вызов под ДРУГИМ именем (прямой `MessageBoxW`, `MessageBoxExW`, ожидание ввода). Такое
/// ловится только чтением; перебор по этому списку ревью круга 2 сделало и ничего не нашло.
#[test]
fn inside_its_module_the_blocking_message_has_one_caller_behind_the_decision() {
    const SRC: &str = include_str!("mod.rs");
    let doom = SRC.find("mod doom {").expect("`doom` на месте");
    let doom = &SRC[doom..doom + SRC[doom..].find("\n}\n").expect("конец `doom` на месте")];
    // Зовы — это все вхождения имени, кроме двух объявлений (`#[cfg]`-пара). Шаблон нарочно без `&`: `fatal(why)` тоже зов.
    let calls = |s: &str| s.matches("fatal(").count() - s.matches("fn fatal(").count();
    assert_eq!(calls(SRC), calls(doom), "имя `fatal` не покидает `doom`: снаружи его не видно, и писать его там незачем");
    assert_eq!(calls(doom), 1, "зов `fatal` ровно один — он живёт в `refuse`");
    let from = doom.find("fn refuse(").expect("`refuse` на месте");
    // Конец тела — первая закрывающая скобка на отступе модуля (4 пробела); внутри `refuse` всё глубже. Без переноса после неё:
    // `refuse` стоит в модуле последним, и его `}` упирается в `}` самого модуля, который в срез уже не вошёл.
    let body = &doom[from..from + doom[from..].find("\n    }").expect("тело `refuse` на месте")];
    assert!(body.contains("fatal("), "единственный зов обязан быть именно в `refuse`, а не где-то ещё в модуле");
    // Аргумент, а не только имя: `refusal_road(true, kit)` прошёл бы проверку на имя и сделал бы блокировку безусловной.
    assert!(
        body.contains("refusal_road(crate::holder::place_for_a_window(), kit)"),
        "дорогу выбирает факт машины, а не литерал и не параметр зовущего"
    );
}

/// «Удавшийся значок к выходу НЕ ведёт» — факт, который до круга 3 держала снятая `exit_code_for` (`exit_code_for(&ok, true) ==
/// None`), а теперь держит форма: зов `refuse` стоит ВНУТРИ разбора `Err`, и со значением `Ok` в эту ветвь не войти. Форму эту
/// компилятор держит сам, но из набора факт ушёл бы молча — ревью круга 2 это и заметило, — поэтому он сторожится здесь.
#[test]
fn a_tray_icon_that_came_up_does_not_lead_to_the_exit() {
    const SRC: &str = include_str!("mod.rs");
    let from = SRC.find("if let Err(e) = &tray_result {").expect("разбор отказа значка на месте");
    let arm = &SRC[from..from + SRC[from..].find("\n        }\n").expect("конец ветви на месте")];
    assert!(arm.contains("refuse("), "выход по отказу значка стоит внутри ветви `Err` — иначе он задел бы и удавшийся значок");
}

/// Отказ старта ложится на диск на ЛЮБОЙ дороге, пока есть куда писать, — и сторожатся ВСЕ дороги, а не та, что под рукой.
///
/// **Почему списком.** Эту потерю ловили дважды, и оба раза сторож был зелёным, потому что смотрел в свою половину: первый
/// проверял безоконную дорогу (и пропустил сообщение ОС), второй — сообщение ОС (и пропустил консольную, которую владелец нашёл
/// живым прогоном: `serve` с чужим ключом сказал всё в консоль, ушёл с кодом 1, а в журнале ноль строк). Дорог у отказа старта
/// четыре, и перечислены они здесь все: пятая, заведённая без записи, краснеет на первом же прогоне.
///
/// Сторож на устройство: ни одну из дорог в тесте не позвать — все завершают процесс, а одна ещё и ждёт «ОК». Что `record_stop`
/// правда пишет, и пишет той же рамкой, проверяет `journal::tests::a_recorded_stop_is_the_same_words_the_person_read`.
#[test]
fn a_startup_refusal_reaches_the_journal_on_every_road() {
    const SRC: &str = include_str!("mod.rs");
    let arm_from = |src: &'static str, head: &str, end: &str| -> &'static str {
        let from = src.find(head).unwrap_or_else(|| panic!("{head} на месте"));
        &src[from..from + src[from..].find(end).unwrap_or_else(|| panic!("конец ветви {head} на месте"))]
    };
    // Дорога сообщения ОС: человек закроет окошко, и это всё, что от отказа останется.
    let os = arm_from(SRC, "RefusalRoad::OsMessage => {", "\n            }");
    assert!(os.contains("record_stop(kit, why)"), "сообщение ОС — и строка на диск: {os}");
    assert!(os.contains("fatal(&crate::journal::stopped(why))"), "человеку — та же рамка, что легла в журнал: {os}");
    // Консольная дорога: печатает `main`, а пишем мы — иначе след есть только в терминале, которого у планировщика нет.
    // Срез — по ИМЕНИ развилки, а не по форме ветви: `Err(e) => {` в этом файле не одна, и первый прогон поймал чужую.
    let console = arm_from(SRC, "fn seen_by_the_person", "\n}");
    assert!(console.contains("record_stop(kit, &format!(\"{e:#}\"))"), "консольная дорога — строка на диск: {console}");
    assert!(
        !console.contains("println!") && !console.contains("eprintln!"),
        "а печать остаётся за `main`, второй раз не повторяем: {console}"
    );
    // Безоконная дорога пишет сама и текстом шире — своим, про дорогу; её сторожит `journal::tests`.
    assert!(SRC.contains("no_place_for_a_window(kit, why)"), "безоконная дорога на месте");
    // Долгоживущие подкоманды: их подъём до развилки окна не доходит вовсе.
    const MAIN: &str = include_str!("../main.rs");
    let product = |src: &'static str| src.split_once("mod tests {").map_or(src, |(before, _)| before);
    assert_eq!(product(MAIN).matches("journal::record_stop(&ctx.kit").count(), 2, "`connect` и `serve` оба кладут отказ подъёма на диск");
    // **И пишущий на каждой дороге ОДИН.** Производители отказа слов на диск не кладут: писали двое, и на одно событие выходило
    // две строки разного начертания (живой прогон 25.11 на Linux). Сторож прошлого круга этого не видел, потому что спрашивал
    // «есть ли запись», а не «сколько»; число считает `journal::tests::one_startup_refusal_leaves_exactly_one_line`, а здесь — те,
    // кому писать больше нельзя.
    for (who, src) in [("gate.rs", include_str!("../gate.rs")), ("single_instance.rs", include_str!("../single_instance.rs"))] {
        assert!(!product(src).contains("journal::write"), "{who} пишет отказ сам — у доносящего выйдет вторая строка");
    }
}

/// Совет «работайте подкомандой» живёт у ТЕХ ДВУХ поводов, которым он верен, и больше ни у кого.
///
/// Вторая половина сторожа на встречу текстов: дорога отказа про обходную подкоманду молчит (это держит
/// `journal::tests::a_refusal_never_denies_and_recommends_serve_in_one_breath`), и если бы совет при этом нигде не стоял, человек
/// на отказе значка остался бы вовсе без выхода. Поводов, которые `serve` правда переживает, двое — значок и оконная система, — и
/// проверяются здесь оба; остальным трём (замок, ключ узла, поиск комплекта) `serve` не помогает, и приписать им его нечем.
#[test]
fn only_the_refusals_that_serve_survives_point_at_it() {
    const MOD: &str = include_str!("mod.rs");
    const WINDOW: &str = include_str!("window.rs");
    let advice = "journal::SERVE_INSTEAD_OF_A_WINDOW";
    let from = MOD.find("if start.tray_is_vital() {").expect("смертельный отказ значка на месте");
    let arm = &MOD[from..from + MOD[from..].find("\n            }").expect("конец ветви на месте")];
    assert!(arm.contains(advice), "отказ значка обязан назвать дорогу в обход окна: {arm}");
    let from = WINDOW.find("Err(e) => super::refuse(").expect("отказ оконной системы на месте");
    // Ветвь в одну строку (так её ставит `rustfmt`): конец — перевод строки.
    let arm = &WINDOW[from..from + WINDOW[from..].find('\n').expect("конец ветви на месте")];
    assert!(arm.contains(advice), "отказ оконной системы — тоже: {arm}");
}

/// Ключ узла не открылся — подъём кончается, и кончается он ОДНОЙ развилкой на оба запуска, а не своей дорогой на месте отказа.
///
/// **Прежнее утверждение этого сторожа держало дефект, и вот чем оно было неверно** (Critical ревью целого 24.11). Он требовал,
/// чтобы в ветви `Err` стоял `refuse`, — и это было правдой про окно и ложью про `serve`: тело подъёма у них ОБЩЕЕ, `refuse`
/// спрашивает только факт машины, и набранный `serve` на машине с рабочим столом получал модальное `MessageBoxW` вместо слов в свою
/// консоль, держа при этом замок единственного экземпляра. Зелёный сторож на верном для одного запуска утверждении — ложный покой;
/// красный был бы вопросом.
///
/// Теперь решение «нет ключа — нет узла» держит ПОДПИСЬ (`peer::start` требует `SecretKey`, и взять его негде, кроме `node::key`),
/// а развилка «куда уходит отказ старта» снова одна — `seen_by_the_person`, которая и отсекает консольный запуск. Сторожить
/// остаётся то, чего подпись не держит: что ключ прочитан ДО цикла сообщений. После `run` главный поток уже у GPUI, `Err` отдать
/// нечему — и всякий, кто перенесёт чтение внутрь, снова окажется перед выбором дороги на месте отказа.
#[test]
fn a_node_key_that_will_not_open_leaves_by_the_one_road_for_both_starts() {
    const SRC: &str = include_str!("mod.rs");
    let read = SRC.find("crate::node::key(kit.state())").expect("ключ читается в теле подъёма");
    let line = &SRC[read..read + SRC[read..].find('\n').expect("конец строки")];
    assert!(line.contains('?'), "отказ ключа обязан уходить `?` — тем и разойдётся по способу запуска: {line}");
    let loop_begins = SRC.find("gpui_kit::application()").expect("цикл сообщений на месте");
    assert!(read < loop_begins, "ключ обязан читаться до цикла сообщений — иначе `?` не дойдёт до развилки, и `serve` потеряет консоль");
    // И своей дороги отказ ключа не заводит: `refuse` на этом пути больше нет.
    assert!(
        !SRC.contains("Err(e) => refuse(&e"),
        "отказ ключа решает дорогу сам — а это третий ответ на вопрос «куда уходит отказ старта»"
    );
}

/// Отказ при старте, когда рабочего стола нет, уходит СЛОВАМИ и кодом, а не в блокирующее сообщение ОС.
///
/// Сторож стоит на ДОРОГУ, а не на оконную станцию живой машины: станцию в тесте не подменить, и прогон идёт как раз там, где
/// рабочий стол есть. Поэтому факт машины входит в `refusal_road` параметром — иначе проверить обе дороги без рабочего стола можно
/// было бы только на машине без рабочего стола, то есть никогда у нас на прогоне.
///
/// Почему это сторожат вовсе: `MessageBoxW` на невидимой оконной станции ждёт «ОК» от того, кого там нет. Запуск по ssh 17.11
/// написал 0 байт, не вышел и держал единственный на комплект замок — закон 5 спеки нарушался тем самым механизмом, который его и
/// доносит, и прошёл мимо пяти ревью, потому что дорогу выбирало место отказа в стеке, а не наличие рабочего стола.
#[test]
fn a_refusal_without_a_desktop_speaks_and_leaves() {
    let dir = crate::project::tempdir::Dir::new();
    let kit = Kit::at(dir.path());
    // Нет рабочего стола, комплект есть — слова в журнал и `stderr`. Блокирующему сообщению ОС здесь не бывать ни при каком отказе.
    assert!(
        matches!(refusal_road(false, Some(&kit)), RefusalRoad::Journal(_)),
        "негде показать окно и есть куда писать — журнал, а не MessageBoxW"
    );
    // Нет и комплекта: отказ пришёл из его поиска (`launch_window` → `window_kit`), журнала не существует — остаётся `stderr`.
    assert!(matches!(refusal_road(false, None), RefusalRoad::Stderr), "журнала нет — но молчать всё равно нельзя");
    // Рабочий стол есть — сообщение ОС, как и было: его человек увидит и закроет, и комплект тут ничего не меняет.
    assert!(matches!(refusal_road(true, Some(&kit)), RefusalRoad::OsMessage));
    assert!(matches!(refusal_road(true, None), RefusalRoad::OsMessage));
    // И слова, которые уходят по второй дороге, называют причину, место и выход — их считает бек, тест журнала сторожит текст.
    assert_ne!(crate::journal::no_place_for_a_window(&kit, "не дался замок"), 0, "отказ окна — исход, а не рабочее состояние");
}

/// `serve` — не урезанная программа: значок он спрашивает такой же, как запуск с окном (`tray::build` в `launched` стоит ДО всякой
/// развилки и зовётся обоими). Разнятся они тем, что значит ОТКАЗ значка, и ещё пятью следствиями способа запуска — всего шесть,
/// по строке таблицы в докстроке `Start`. Здесь сверяются четыре; «файл параметров» проверяется зовом `cfg::require_file` в теле
/// `launched`, «обслуживание при старте» — тестом `link::tests::a_typed_serve_serves_whatever_the_autostart_checkbox_says`.
///
/// **Чего этот тест НЕ сторожит: единственности пути подъёма.** Сторожа у неё нет вовсе, и выдумывать его дешевле не вышло. В
/// сборке с окном `fn serve` в `main.rs` закрыт `#[cfg(not(feature = "gui"))]` и в неё не компилируется — но `connect` там есть, и
/// он берёт тот же замок, ту же `peer_wiring` и тот же `start_with_enabled`: `Cmd::Serve => connect(&ctx)` прошло бы и компилятор,
/// и этот тест, и программа снова получила бы `serve` без значка и без журнала окна. Держит закон только ревью ветви `Cmd::Serve`.
#[test]
fn serving_without_a_window_still_raises_the_tray_icon() {
    // Главное: отказ значка смертелен ровно там, где без него заводится ловушка — у окна. `serve` его переживает, иначе бек без
    // рабочего стола отказывался бы работать вовсе, а спека разрешает его дословно.
    //
    // Спрашивается это одним предикатом (`tray_is_vital`), и так с круга правок 22.11: прежде рядом стояла `exit_code_for`, второй
    // ответ на тот же вопрос, и смертельный отказ уходил двумя шагами — сообщением и выходом ниже по тексту. Теперь выход несёт
    // `refuse` (`-> !`), и ответ один.
    assert!(!Start::Serve.tray_is_vital(), "`serve` без значка работает: узел, дверь, команды");
    for hidden in [false, true] {
        let w = Start::Window { hidden };
        assert!(w.tray_is_vital(), "{w:?}: окно без значка — ловушка, из неё нет выхода");
    }
    // Ещё три отличия — те же, что в докстроке `Start`; пятое и шестое сверяются не здесь (см. докстроку теста).
    assert!(Start::Window { hidden: false }.shows_window(), "двойной щелчок окно показывает");
    assert!(!Start::Window { hidden: true }.shows_window(), "автозапуск при входе — нет");
    assert!(!Start::Serve.shows_window(), "`serve` окна при старте не показывает никогда");
    assert!(Start::Serve.speaks_to_console(), "`serve` обязан напечатать исход словами");
    assert!(!Start::Window { hidden: false }.speaks_to_console(), "у окна консоли нет");
    assert!(!Start::Serve.asks_first_copy_to_show(), "вторая копия `serve` отказывает словами, а не показывает чужое окно");
    assert!(Start::Window { hidden: false }.asks_first_copy_to_show(), "второй щелчок по ярлыку поднимает окно первой копии");
}

#[test]
fn a_failed_save_opens_the_tab_that_holds_the_fields() {
    assert_eq!(tab_for_unsaved_switch(), Tab::Link, "поля живут на «Связи», туда и вести");
}

#[test]
fn tabs_are_named_as_they_are_labelled() {
    assert_eq!(Tab::ALL, [Tab::Link, Tab::Tools, Tab::Log]);
    assert_eq!(Tab::ALL.len(), 3);
    assert_eq!(Tab::default(), Tab::Link, "окно открывается на «Связи» — она первая по контракту");
    for (i, t) in Tab::ALL.iter().enumerate() {
        assert_eq!(Tab::ALL.iter().position(|x| x == t), Some(i));
    }
}

#[test]
fn kind_marks_are_icons_say_and_head_have_none() {
    assert_eq!(Kind::Ok.mark(), "✓");
    assert_eq!(Kind::Warn.mark(), "!");
    assert_eq!(Kind::Fail.mark(), "✗");
    assert_eq!(Kind::Say.mark(), "");
    assert_eq!(Kind::Head.mark(), "");
}

#[test]
fn the_badge_sits_in_the_corner_and_says_up_or_down() {
    let base = image::load_from_memory(TRAY_PNG).unwrap().to_rgba8();
    let up = badge(&base, TrayState::Up);
    assert_eq!(up.dimensions(), base.dimensions());
    let w = up.width() as usize;
    let at = |img: &image::RgbaImage, x: usize, y: usize| img.get_pixel(x as u32, y as u32).0[..3].to_vec();
    let c = w - 1 - (w as f32 * 0.22) as usize;
    assert_eq!(at(&up, c, c), vec![0x2f, 0x8f, 0x4e]);
    let down = badge(&base, TrayState::Off);
    assert_eq!(at(&down, c, c), vec![0x8d, 0x86, 0x7e]);
    // Провал вердикта — свой цвет, не зелёный и не жёлтый «занято».
    let warn = badge(&base, TrayState::Warn);
    assert_eq!(at(&warn, c, c), vec![0xe8, 0x7a, 0x14]);
    let p = at(&down, 2, 2);
    assert!(p[0] == p[1] && p[1] == p[2], "{p:?}");
}

#[test]
fn the_busy_badge_is_yellow_and_not_greyed() {
    let base = image::load_from_memory(TRAY_PNG).unwrap().to_rgba8();
    let busy = badge(&base, TrayState::Busy);
    let w = busy.width() as usize;
    let at = |img: &image::RgbaImage, x: usize, y: usize| img.get_pixel(x as u32, y as u32).0[..3].to_vec();
    let c = w - 1 - (w as f32 * 0.22) as usize;
    assert_eq!(at(&busy, c, c), vec![0xfa, 0xcc, 0x1f]);
    // Занято — не обесцвечивается, в отличие от «без связи» (та же точка
    // вдали от кружка остаётся такой же, как в исходном PNG).
    assert_eq!(at(&busy, 2, 2), at(&base, 2, 2));
}

/// Прежняя `tray_state` (своё правило значка: «поднята связь — зелёный»)
/// удалена вместе с этим тестом: двух правд о значке быть не должно, а
/// состояние теперь считает точка карточки — `tray_state_now`, и
/// сторожит его `tray::tests::the_tray_follows_the_card_order`.
#[test]
fn tooltip_names_the_phase_and_minutes() {
    let now = Instant::now() + Duration::from_secs(3600);
    let r = Running {
        which: Which::Export,
        started: now - Duration::from_secs(12 * 60),
        phase: Phase::Decompile,
        seen: now,
        stale_noted: false,
    };
    let ok = Verdict::Ready;
    assert_eq!(
        tray_tooltip(Some(&r), &State::Up { since: now }, "tunnel", &ok, None, now),
        "1c-connect: выгружаю конфигурацию из 1С, 12 мин"
    );
    let fresh = Running { started: now, seen: now, ..r };
    assert_eq!(tray_tooltip(Some(&fresh), &State::Off, "tunnel", &ok, None, now), "1c-connect: выгружаю конфигурацию из 1С, меньше минуты");
    assert_eq!(tray_tooltip(None, &State::Up { since: now }, "tunnel", &ok, None, now), "1c-connect: подключён");
    // Находка 22 осмотра 10.11: в локальном режиме подключаться не к чему —
    // подсказка называет предмет выключателя, а не связь.
    assert_eq!(tray_tooltip(None, &State::Up { since: now }, "local", &ok, None, now), format!("1c-connect: {} включён", crate::SUBJECT));
    assert_eq!(tray_tooltip(None, &State::Connecting, "local", &ok, None, now), format!("1c-connect: {} не включён", crate::SUBJECT));
    assert_eq!(tray_tooltip(None, &State::Connecting, "tunnel", &ok, None, now), "1c-connect: не подключён");
    // Выключатель выключен — то же слово, что у карточки (круг починки 1
    // задач 2+8, Important 1): «не подключён» было бы ложью про связь.
    assert_eq!(tray_tooltip(None, &State::Off, "tunnel", &ok, None, now), format!("1c-connect: {}", panel::OFF_WORD));
    // Причина замка — в подсказке значка; идущая операция её побеждает
    // (тот же порядок разрешения, что в карточке).
    let why = Some("не задан пользователь базы");
    assert_eq!(tray_tooltip(None, &State::Off, "local", &ok, why, now), "1c-connect: нельзя включить: не задан пользователь базы");
    assert_eq!(tray_tooltip(Some(&r), &State::Off, "local", &ok, why, now), "1c-connect: выгружаю конфигурацию из 1С, 12 мин");
}

/// Круг починки 1 задач 2+8, Important 1: подсказка значка и карточка
/// состояния — два ответа на один вопрос «почему не работает», и второй
/// словарь на тот же вопрос уже однажды разошёлся (находка живого прогона
/// 9.11). Тест держит оба читателя у одного и того же слова, в обоих
/// режимах — режим подсказка с находки 22 спрашивает, но на выключенном
/// выключателе слово у неё и у карточки одно и то же (`OFF_WORD`).
#[test]
fn the_tray_tooltip_and_the_card_agree_while_the_switch_is_off() {
    let now = Instant::now();
    for mode in ["local", "tunnel"] {
        let tip = tray_tooltip(None, &State::Off, mode, &Verdict::Checking, None, now);
        let card_title = panel::card(None, &State::Off, mode, &Verdict::Checking, None, now).title;
        assert!(tip.contains(&card_title), "{mode}: подсказка «{tip}» не содержит слова карточки «{card_title}»");
    }
}

// Проба снятого `tick_redraw` уехала в `state::link::tests`
// (`the_clock_runs_only_while_the_progress_card_is_alive`), и одно её
// утверждение уехало исправленным: кадра открытому окну в покое оно требовало
// ради счётчика минут, которого на экране нет (довод — там же, у пробы).
// Второе — «не чаще прежнего шага» — ушло вместе с порогом: порога больше нет,
// потому что нет и самой перерисовки по сроку.

#[test]
fn a_panicking_worker_still_reports_the_end_of_the_work() {
    use super::{guarded, Ev, PANIC_TEXT};
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    guarded(&tx, || -> Ev { Ev::Done { err: None, cancelled: false } }, || -> Ev { unreachable!("тело не паниковало") });
    assert!(matches!(rx.try_recv().unwrap(), Ev::Done { err: None, cancelled: false }));

    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    guarded(&tx, || -> Ev { panic!("ой") }, || Ev::Done { err: Some("сломалось".into()), cancelled: false });
    std::panic::set_hook(prev);
    match rx.try_recv().unwrap() {
        Ev::Line(l) => assert_eq!((l.kind, l.text.as_str()), (Kind::Fail, PANIC_TEXT)),
        _ => panic!("первой должна идти строка в журнал"),
    }
    // Без этого `busy` остался бы навсегда и кнопки — заблокированными.
    assert!(matches!(rx.try_recv().unwrap(), Ev::Done { err: Some(_), cancelled: false }));
}

#[test]
fn which_titles_are_the_old_log_lines() {
    assert_eq!(Which::Install.title(), "— устанавливаю —");
    assert_eq!(Which::Uninstall.title(), "— снимаю расширение —");
    assert_eq!(Which::Export.title(), "— выгружаю из 1С —");
    assert_eq!(Which::Import.title(), "— загружаю в 1С —");
}

#[test]
fn working_is_true_while_busy_connecting_or_a_background_refresh_is_in_flight() {
    use super::Busy;
    let mut d = LinkData::new(None);
    assert!(!d.working(), "покой");
    d.busy = Some(Busy::Check);
    assert!(d.working(), "операция/проверка идёт");
    d.busy = None;
    d.link = State::Connecting;
    assert!(d.working(), "подключение туннеля идёт");
    d.link = State::Off;
    assert!(!d.working());
    d.pending = 1;
    assert!(d.working(), "фоновое обновление состояния идёт");
    d.pending = 0;
    assert!(!d.working());
}

#[test]
fn first_phase_of_each_operation() {
    assert_eq!(first_phase(Which::Export), Phase::Decompile);
    assert_eq!(first_phase(Which::Import), Phase::Pull);
    assert_eq!(first_phase(Which::Install), Phase::Install);
    assert_eq!(first_phase(Which::Uninstall), Phase::Uninstall);
}

/// Отменяются и обмен с git, и работа платформы. Выгрузка и загрузка
/// добавлены 25.10: `local::call` научился замечать флаг и добивать куст
/// процессов через Job Object, а до того самые долгие операции отмены не
/// имели вовсе (STATUS, техдолг 16).
#[test]
fn git_and_platform_phases_can_be_cancelled() {
    for p in [Phase::Push, Phase::Pull, Phase::Decompile, Phase::Load] {
        assert!(can_cancel(p), "{p:?}");
    }
    // Установка расширения и проверка — минуты и секунды, не десятки
    // минут: кнопку им не даём, чтобы она не обещала больше, чем нужно.
    for p in [Phase::Install, Phase::Uninstall, Phase::Check] {
        assert!(!can_cancel(p), "{p:?}");
    }
}

#[test]
fn done_clears_progress_and_renews_cancel() {
    let mut d = LinkData::new(None);
    let now = Instant::now();
    d.progress = Some(Running { which: Which::Export, started: now, phase: Phase::Push, seen: now, stale_noted: false });
    let old_cancel = d.cancel.clone();
    old_cancel.store(true, Ordering::Relaxed);
    on_done(&mut d, None, false);
    assert!(d.progress.is_none());
    assert!(!d.cancel.load(Ordering::Relaxed));
    assert!(!Arc::ptr_eq(&old_cancel, &d.cancel));
}

/// Успех говорит — наблюдение владельца 30.10 («по журналу непонятно, успех
/// это или нет»): щелчок уходит в поток и пишет «убираю записи MCP…», а ответ
/// CLI агента идёт 6–8 с, и прежнее молчание на успехе оставляло в журнале
/// незаконченную фразу. Молчание годилось, пока действие было мгновенным.
/// По-прежнему отдельно говорит то, что не совпало с тем, что попросила
/// галочка (`on`), и отказ `merge`/`remove`.
/// `editors::setup`/`teardown` отдают то, что `look` увидел на диске ПОСЛЕ
/// правки, а не факт успеха `merge`/`remove` — любой `Ok`, не совпавший с
/// `on`, обязан назвать, что увидел `look`, и показать это провалом, не
/// молчаливой победой.
#[test]
fn success_is_silent_and_a_mismatch_speaks() {
    let done_on = setup_line("Zed", true, Ok(crate::editors::Found::Ours)).unwrap();
    assert_eq!(done_on.kind, Kind::Ok, "{done_on:?}");
    // По смыслу, а не по букве прежних слов: строка называет предмет и говорит, что он открыт.
    assert!(done_on.text.contains(crate::SUBJECT) && done_on.text.contains("открыт"), "{done_on:?}");
    for off in [crate::editors::Found::Absent, crate::editors::Found::Missing] {
        let done_off = setup_line("Zed", false, Ok(off)).unwrap();
        assert_eq!(done_off.kind, Kind::Ok, "{done_off:?}");
        assert!(done_off.text.contains(crate::SUBJECT) && done_off.text.contains("закрыт"), "{done_off:?}");
    }

    let still_absent = setup_line("Zed", true, Ok(crate::editors::Found::Absent)).unwrap();
    assert_eq!(still_absent.kind, Kind::Fail, "{still_absent:?}");
    assert!(still_absent.text.contains("не удалось настроить"), "{still_absent:?}");
    assert!(still_absent.text.contains("серверы не настроены"), "{still_absent:?}");

    let still_there = setup_line("pi", false, Ok(crate::editors::Found::Ours)).unwrap();
    assert!(still_there.text.contains("не удалось убрать записи"), "{still_there:?}");

    // Пункт 3 ревью целого: включение на занятом чужим имени — отказ, а снятие
    // на том же итоге — успех со словами о том, что осталось: наши записи
    // убраны, чужая не наша не только чтобы её писать, но и чтобы ею нас
    // запирать. Молчать на снятии нельзя — человек просил снять записи с этими
    // именами и обязан узнать, какая осталась и почему.
    let foreign_on = setup_line("pi", true, Ok(crate::editors::Found::Foreign(vec!["1c".into()]))).unwrap();
    assert_eq!(foreign_on.kind, Kind::Fail, "{foreign_on:?}");
    assert!(foreign_on.text.contains("занята чужой командой"), "{foreign_on:?}");

    let foreign_off = setup_line("pi", false, Ok(crate::editors::Found::Foreign(vec!["1c".into()]))).unwrap();
    assert_eq!(foreign_off.kind, Kind::Ok, "{foreign_off:?}");
    // Не «наши записи убраны»: в этом состоянии наших записей могло не быть
    // вовсе, и тогда прежний текст сообщал о работе, которой не было
    // (находка 3 ре-ревью четвёртого круга).
    assert!(foreign_off.text.contains("наших записей больше нет"), "{foreign_off:?}");
    assert!(foreign_off.text.contains("1c"), "{foreign_off:?}");
    assert!(!foreign_off.text.contains("не удалось"), "просьбу выполнили — отказом это звать нельзя: {foreign_off:?}");

    let refused = setup_line("Zed", true, Err(vec!["vrunner".into()])).unwrap();
    assert!(refused.text.contains("занята чужой командой"), "{refused:?}");
}

/// Задача 5, решение владельца («руки важнее знания»): скилл отказал (чужая
/// папка на месте скилла), а записи MCP уже поставлены — отказ скилла не
/// отменяет их. Строка журнала обязана назвать ОБА исхода, а не только
/// неудачный, иначе человек, которому сказали половину, второй не узнает.
#[test]
fn a_refused_skill_does_not_cost_the_agent_its_mcp_entries() {
    let mcp = setup_line("Zed", true, Ok(crate::editors::Found::Ours)).unwrap();
    let skill = skill_line(true, Ok(crate::editors::Found::Foreign(vec!["чужая-папка".to_string()])));
    let line = agent_line(mcp, skill);

    // Обе половины в тексте: записи MCP на месте, и имя чужой папки у скилла.
    assert!(line.text.contains("на месте"), "{line:?}");
    assert!(line.text.contains("чужая-папка"), "{line:?}");
    // Половина со скиллом не как просили — строка обязана это показать.
    //
    // Решение владельца 31.10 (повод 2): этой строкой дело и ограничивается.
    // Галочка при этом ОСТАЁТСЯ стоять — она отражает записи MCP, а про
    // навыки говорит вот эта самая строка журнала, и больше ничто. Прежде
    // здесь склеивались обе половины — `editors::both`, — и чужая папка на
    // месте скилла снимала галочку с полностью настроенного агента; самой
    // склейки больше нет (круг исправления 31.10, пункт 3).
    // Утверждения про галочку тут нет нарочно: после правки половину со
    // скиллом в неё некому нести, и проверка свелась бы к пересказу тела
    // `tray::agent_checked` — такая не падает ни в одном состоянии мира.
    assert_eq!(line.kind, Kind::Fail, "{line:?}");
}

/// Important 1 кругового ревью: та же беда, что уже чинили для MCP
/// (`success_is_silent_and_a_mismatch_speaks`, «наших записей больше нет», а
/// не «наши убраны») — здесь могло не быть ни одного нашего скилла вовсе,
/// только чужая папка, и «наш убран» сообщало бы о работе, которой не было.
#[test]
fn a_foreign_skill_left_alone_at_removal_is_not_called_our_own() {
    let line = skill_line(false, Ok(crate::editors::Found::Foreign(vec!["beta".to_string()])));
    assert_eq!(line.kind, Kind::Ok, "{line:?}");
    assert!(line.text.contains("наших больше нет"), "{line:?}");
    assert!(line.text.contains("beta"), "{line:?}");
    assert!(!line.text.contains("наш убран"), "просьбу выполнили — отказом или работой, которой не было, это звать нельзя: {line:?}");
}

/// Пункт 5 ревью целого, первая половина: та же беда в соседней ветке —
/// снятие при ПУСТОМ доме говорило «убран». `remove` отвечает одним и тем же
/// `Found::Absent` и когда унёс наши каталоги, и когда уносить было нечего
/// вовсе, различить эти случаи `skill_line` нечем — значит слово обязано быть
/// правдой в обоих. Падает на возврате к «убран».
#[test]
fn a_removal_with_nothing_of_ours_to_take_does_not_claim_work() {
    let line = skill_line(false, Ok(crate::editors::Found::Absent));
    assert_eq!(line.kind, Kind::Ok, "{line:?}");
    assert!(line.text.contains("наших больше нет"), "{line:?}");
    assert!(!line.text.contains("убран"), "о работе, которой могло не быть, говорить нельзя: {line:?}");

    // Включение по-прежнему говорит о работе: там `Found::Ours` — это и есть
    // доказательство, что наши каталоги на месте.
    let on = skill_line(true, Ok(crate::editors::Found::Ours));
    assert!(on.text.contains("поставлен"), "{on:?}");
}

/// Круг 4, точка 2: причина отказа `skills::state()` обязана дойти до строки
/// журнала щелчка СЛОВАМИ, а не обернуться молчаливым «скиллов нет». Круг 5,
/// пункт 3: держим это на САМОМ решении (`skills_plan`), а не на печати уже
/// готовой ошибки — прежний тест звал `skill_line(true, Err(vec![why]))` и
/// остался бы зелёным, проглоти причину кто-нибудь внутри `skills_half`.
/// Функция чистая, так что в среду не ходим вовсе: правила задачи запрещают
/// править `LOCALAPPDATA`/`HOME` на общем прогоне.
///
/// Падает на обеих подменах, от которых стоит: проглотить причину
/// (`state.ok()`, решение «раскладывать») — падает `expect_err`; подставить
/// вместо неё пустую строку — падает `contains`.
#[test]
fn the_click_log_line_carries_the_state_dir_refusal_in_words() {
    let home = std::path::PathBuf::from("/home/a/.agents/skills");
    let why = crate::ops_host::STATE_DIR_REFUSAL.to_string();

    let line = skills_plan::<()>(true, Some(home.clone()), false, Err(why.clone()))
        .expect_err("отказ состояния — не раскладка: писать отпечатки некуда");
    assert_eq!(line.kind, Kind::Fail, "{line:?}");
    assert!(line.text.contains(&why), "причина обязана быть в строке целиком: {line:?}");

    // Без отказа решение — именно разложить, и в тот самый дом.
    let ready = skills_plan(true, Some(home.clone()), false, Ok(())).expect("состояние годно — раскладываем");
    assert_eq!(ready, (home.clone(), ()), "дом агента обязан дойти до раскладки неизменным");

    // Дома не узнать — ни раскладки, ни молчания.
    let no_home = skills_plan::<()>(true, None, false, Ok(())).expect_err("без дома агента раскладывать некуда");
    assert_eq!(no_home.kind, Kind::Fail, "{no_home:?}");

    // Общий дом ещё нужен соседу: снятие не трогает его тексты, и это не отказ.
    let kept = skills_plan::<()>(false, Some(home.clone()), true, Ok(())).expect_err("общий дом не трогаем");
    assert_eq!(kept.kind, Kind::Ok, "{kept:?}");
    assert!(kept.text.contains("ещё нужен другому агенту"), "{kept:?}");
    // А при ВКЛЮЧЕНИИ тот же сосед раскладке не мешает.
    assert!(skills_plan(true, Some(home.clone()), true, Ok(())).is_ok(), "включение общий дом не отменяет");
}

/// Задача 6 и круг исправления 31.10 (пункт 1): запуск окна человек ни о чём
/// не просил, и строка в журнал появляется только тогда, когда ЕСТЬ О ЧЁМ
/// сказать. Молчание при пустом результате — решение владельца: иначе при
/// каждом старте человек читает одно и то же и перестаёт читать журнал вовсе.
///
/// А вот оставленный каталог — повод говорить. С 31.10 навыки не гасят
/// галочку и не красят набор, журнал остался единственной поверхностью, и
/// молчание здесь означало бы, что человек с неразложенными навыками не
/// узнает о них НИКОГДА (спека 31.10: «Молчаливое „всё хорошо“ при
/// неразложенных навыках — не то, о чём просили»).
///
/// Падает на трёх подменах, от которых стоит: вернуть `kept` в исключение из
/// `Done::quiet` — падает `kept_only`; выкинуть ранний возврат по
/// `Done::quiet` (молчание станет строкой «скиллы — » ни о чём) — падает
/// `is_none` на пустом; перестать называть правленый скилл — падает
/// `contains("beta")`.
#[test]
fn the_startup_delivery_speaks_whenever_there_is_something_to_say() {
    // Менять было нечего И оставлять нечего — молчим.
    assert!(refresh_line("Zed", &crate::skills::Done::default()).is_none(), "пустой результат — молчание");

    // Один только оставленный каталог — работы не было, а сказать есть что:
    // навыки у человека не встали, и больше ему об этом сказать нечему.
    let kept_only = crate::skills::Done { kept: vec!["beta".to_string()], ..Default::default() };
    let kept_line = refresh_line("Zed", &kept_only).expect("неразложенный навык обязан быть назван");
    assert!(kept_line.text.contains("Zed"), "{kept_line:?}");
    assert!(kept_line.text.contains("beta"), "имя каталога обязано быть в строке: {kept_line:?}");
    assert_eq!(kept_line.kind, Kind::Warn, "зелёная строка про неразложенный навык читается как успех: {kept_line:?}");

    // Работа была И что-то оставлено — цвет по худшему: оставленный каталог
    // не становится успехом оттого, что рядом поставили другой.
    let done = crate::skills::Done { added: vec!["1c".to_string()], updated: vec!["cf-edit".to_string()], kept: vec!["beta".to_string()] };
    let line = refresh_line("Zed", &done).expect("работа была — о ней говорят");
    assert_eq!(line.kind, Kind::Warn, "{line:?}");
    assert!(line.text.contains("Zed"), "{line:?}");
    assert!(line.text.contains("1c"), "{line:?}");
    assert!(line.text.contains("cf-edit"), "{line:?}");
    assert!(line.text.contains("beta"), "правленый обязан быть назван: {line:?}");
}

/// Доставка навыков при запуске окна решается одним условием — есть ли в
/// комплекте что доставлять. Прежде вторым был режим, и он уехал со средой
/// (11.11): агенты живут там, где человек.
#[test]
fn the_startup_delivery_asks_only_whether_the_kit_has_anything() {
    assert!(delivery_needed(true), "комплект со скиллами — доставка нужна");
    assert!(!delivery_needed(false), "в комплекте нечего доставлять");
}

/// Круг исправления задачи 6, пункт 3: `allowed` таблицей — тем же приёмом,
/// которым уже закреплён `skills_plan` чуть выше. Падает на обеих подменах,
/// от которых стоит: `Found::Ours` → `Found::Foreign` пропустила бы индекс
/// 1 (чужую запись сочли бы разрешением); `.is_ok()` пропустила бы и его, и
/// индекс 2 (`Absent` тоже читаемый результат, но разрешения не несёт).
#[test]
fn allowed_lets_through_only_our_own_records() {
    use crate::editors::Found;
    let looks: Vec<Result<Found, String>> = vec![
        Ok(Found::Ours),
        Ok(Found::Foreign(vec!["beta".to_string()])),
        Ok(Found::Absent),
        Ok(Found::Missing),
        Err("не прочитать".to_string()),
        Ok(Found::Ours),
    ];
    assert_eq!(allowed(&looks), vec![0, 5]);
}

/// Итог щелчка из канала, мимо прочих событий (`guarded` шлёт перед паникой
/// ещё и строку в журнал) — тем же приёмом, что `loudness_of_the_pass` в
/// `facts::tests`: поддельный канал `Ui::for_test` и `block_on`.
fn next_agent(rx: &mut futures::channel::mpsc::UnboundedReceiver<Ev>) -> (usize, Option<Line>, Instant) {
    loop {
        match futures::executor::block_on(futures::StreamExt::next(rx)).expect("поток щелчка не ответил") {
            Ev::Agent { i, line, started } => return (i, line, started),
            _ => continue,
        }
    }
}

/// Шов щелчка галочки: защёлка, её срок и ответ потока. Тело поддельное —
/// настоящее (`agent_work`) зовёт CLI агента и пишет в файлы человека;
/// проверяется здесь всё остальное, то есть ровно то, что сломалось бы.
#[test]
fn an_agent_click_is_latched_and_answers_with_its_own_event() {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    // Якорь в будущем: на свежей машине `Instant::now() - 90 с` паникует.
    let now = Instant::now() + Duration::from_secs(3600);
    let said = Line { kind: Kind::Fail, text: "Zed: не удалось настроить".into() };

    in_app_with(
        |ui| ui.tx = tx,
        |cx| {
            let mine = said.clone();
            assert!(toggle_agent_ui(cx, 0, true, now, move || Some(mine)), "первый щелчок не приняли");
            // Признак работы на принятом щелчке — строка в журнал: щёлкают из трея,
            // при закрытом окне, и до 25 с человеку иначе не видно ничего.
            let started_line = journal_lines(cx).last().expect("принятый щелчок не сказал в журнал ни слова").clone();
            assert_eq!(started_line.kind, Kind::Say, "{started_line:?}");
            // По смыслу, а не по букве прежних слов: строка называет предмет (`crate::SUBJECT`) и говорит, что работа пошла.
            assert!(started_line.text.contains(crate::SUBJECT), "{started_line:?}");

            // Второй щелчок по тому же агенту не принят — и это предупреждение, а не
            // отказ работы: ничего не сломалось, надо дождаться ответа.
            assert!(!toggle_agent_ui(cx, 0, true, now, || unreachable!("второй поток на одного агента")));
            let lines = journal_lines(cx);
            assert_eq!(lines.last().unwrap().kind, Kind::Warn, "{:?}", lines.last());
            // Сосед при этом не заперт: работы у агентов разные.
            assert!(toggle_agent_ui(cx, 1, false, now, || None), "щелчок по соседнему агенту заперт чужой работой");

            // Оба принятых щелчка отвечают своим событием с тем, что отдало тело;
            // порядок финиша потоков произволен, поэтому разбираем по индексу.
            let mut got = [next_agent(&mut rx), next_agent(&mut rx)];
            got.sort_by_key(|(i, ..)| *i);
            assert_eq!(got[0], (0, Some(said), now));
            assert_eq!(got[1], (1, None, now));

            // Срок отпускает защёлку аварийно: `editors::cli` ждёт `c.output()` без
            // предела, и без этого галочка зависшего агента была бы мертва до
            // перезапуска приложения.
            let later = now + AGENT_CLICK_LOST + Duration::from_secs(1);
            assert!(!agent_click_busy(crate::gui::enrollment(cx).agent_clicks[0], later), "срок не вышел");
            assert!(toggle_agent_ui(cx, 0, true, later, || None), "по истечении срока щелчок всё равно не пускают");
            assert_eq!(next_agent(&mut rx), (0, None, later), "ответ пришёл с отметкой не своего щелчка");
            // Запоздавший ответ отпущенного щелчка безвреден: защёлку живого он не
            // снимает — сверка по отметке (`on_agent`).
            on_agent(cx, 0, None, now);
            assert_eq!(crate::gui::enrollment(cx).agent_clicks[0], Some(later), "запоздавший ответ снял защёлку следующего щелчка");
            on_agent(cx, 0, None, later);
            assert_eq!(crate::gui::enrollment(cx).agent_clicks[0], None, "свой ответ защёлку не снял");

            // Паника в потоке — тоже ответ: иначе агент оставался бы неподатливым до
            // срока без всякой причины.
            let prev = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            assert!(toggle_agent_ui(cx, 2, true, now, || panic!("CLI упал")));
            let panicked = next_agent(&mut rx);
            std::panic::set_hook(prev);
            assert_eq!(panicked, (2, None, now));
            on_agent(cx, 2, None, now);
            assert_eq!(crate::gui::enrollment(cx).agent_clicks[2], None, "паника оставила галочку агента мёртвой");
        },
    );
}

/// Пункт 7: щелчок и сразу «Выход» могли оборвать процесс между `remove` и
/// `add` и оставить агента вовсе без записи `1c` — человек просил её поставить,
/// а не получил ни старой, ни новой (чужой настройки там не теряется: к CLI с
/// занятым чужим именем мы не идём вовсе). Выход ждёт потоки щелчка тем же
/// порядком, что сеанс, и по истечении уходит всё равно.
#[test]
fn quitting_waits_for_clicks_in_flight_but_not_forever() {
    let live = AtomicUsize::new(1);
    let t0 = Instant::now();
    assert!(!wait_quiet(&live, Duration::from_millis(200)), "ждали вечно");
    assert!(t0.elapsed() >= Duration::from_millis(200), "срок не выдержан");

    live.store(0, Ordering::Relaxed);
    assert!(wait_quiet(&live, Duration::from_secs(5)), "ждать было нечего");
}

/// Узел говорит СВОИМ словарём, а окно его переводит — не наоборот.
///
/// Проверка стоит здесь, а не рядом с `peer_out::Out`: предмет у неё — ПЕРЕВОД (`line_of`), а перевод делает окно. У самого `Out` проверок нет вовсе, и это не упущение: он чистые данные, и без окна проверять в нём нечего.
#[test]
fn the_node_speaks_its_own_words_and_the_window_translates() {
    use crate::peer_out::Out;
    let out = Out::Say(common::Event::Fail("не дозвонился".into()));
    let Out::Say(e) = &out else { panic!("{out:?}") };
    assert_eq!(line_of(e).unwrap().text, "не дозвонился");
}
