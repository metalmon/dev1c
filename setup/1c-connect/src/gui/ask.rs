//! Экран запроса разрешения: ЧТО на нём написано.
//!
//! Блок закреплён законом окна (`interface-blocks.md`, раздел «Экран запроса разрешения», решения владельца 8.12.2026): вопрос на
//! всё окно, вопрос ровно один, меню нет, красного нет, в раскладке — предметы, направление несёт стрелка.
//!
//! **Почему содержимое отдельно от отрисовки.** Слова этого экрана трижды за один вечер оказывались неправдой — «со второго
//! компьютера» при том, что сторон у карточки сколько угодно; «запрос действителен ещё 12 минут» при сроке заявки в пять; «права
//! назначает её хозяин» про то, чего мы не знаем. Пока они жили внутри отрисовки, проверить их было нечем: окно из прогона не
//! показать. Здесь они — чистое значение, и тесты рядом читают его так же, как человек читает экран.
//!
//! Чего здесь НЕТ и почему: ни строчки про то, как устроено доверие, ни полного отпечатка (решение владельца 10.11 — четыре знака
//! в конце), ни обещаний о чужой машине. Экран называет предметы и того, кто решает, а не то, чего мы не знаем.

use crate::cfg::Cfg;
use crate::enroll::{About, Request};
use std::time::Duration;

/// Подпись стороны раскладки. Слова словаря закона окна, и вторых у них нет.
pub const THAT: &str = "Тот компьютер";
pub const THIS: &str = "Этот компьютер";

/// Куда смотрит стрелка — НА СТОРОНУ С БАЗОЙ, потому что показывает она «кто к чему обращается», а не «кто кому звонил».
///
/// В паре «база на том компьютере» (сочетание 3) агенты стоят здесь, а база там, и стрелка разворачивается влево. Второго способа
/// сказать направление на экране нет: прозу про движение закон запрещает.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Base,
    Agents,
}

/// Одна сторона раскладки: подпись, доверенная строка, предмет и подробность.
///
/// **Порядок строк — это защита, а не вёрстка** (находка проверки безопасности на коммит `0cbfc21`, перенесённая сюда вместе с
/// диалогом). Самоназвание сочиняет ТА сторона, и чистка `wire::SaysName` пропускает кавычки и точки — они бывают в настоящих
/// именах. Поставь его выше отпечатка, и именем вроде «Банк», отпечаток …0000» дорисовывается строка, которую невнимательный
/// человек прочитает как нашу. Поэтому первым в колонке стоит `print` — то, что проверено, — а сочинённое именем идёт ниже и
/// внутри кавычек: подделать прочитанное выше нечем.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    pub cap: &'static str,
    /// Доверенная строка: отпечаток ключа, и только он. `None` — у этой стороны (у нашей) отпечатка нет.
    pub print: Option<String>,
    /// Предмет — существительным: «агентский клиент», «агенты», имя базы, имя компьютера. Никаких глаголов.
    pub name: String,
    /// Подробность вполсилы. `None` — сказать больше нечего.
    pub what: Option<String>,
}

/// Весь экран одним значением.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// Что произошло — официально и безлично: имени того, кто запрашивает, протокол не несёт, и выдумывать его нечем.
    pub event: String,
    pub left: Party,
    pub right: Party,
    pub toward: Toward,
    /// Что будет после разрешения. Отдельными фразами, а не одним абзацем: вторая говорит про права, и у сочетания 3 она про то,
    /// КТО их решает, а не про то, какие они.
    pub means: Vec<String>,
    /// Ждут ли ответа другие запросы. Вопрос на экране всё равно один (закон): второй закрыл бы собою первый.
    pub queue: Option<String>,
    /// Сколько осталось на ответ — срок ЗАЯВКИ (`enroll::DECISION`), а не срок двери (`guest::RECEPTION`). Смешивать их нельзя:
    /// человек отвечает на заявку.
    pub term: String,
}

/// **Секунда, пока на экране вопроса нет ответов** — защита от нажатия, которого человек не делал.
///
/// Находка автоматической проверки безопасности на этот же коммит: вопрос занимает всё окно и встаёт по приходу заявки, то есть
/// ПОД КУРСОМ, а жёлтое «Разрешить» оказывается там же, где секунду назад стояла главная кнопка подвала («Проверить»,
/// «Сохранить»). Щелчок, начатый по прежней кнопке, достался бы чужому ключу — и время прихода заявки выбирает не человек, а та
/// сторона.
///
/// Мера — не запертая кнопка (закон окна 7 этого не допускает), а ПУСТОЙ слот: первую секунду вопрос стоит без ответов, и
/// нажимать нечего.
///
/// **Считается она от ПОКАЗА ЭТОГО вопроса, а не от прихода заявки** (вторая находка той же проверки, на круг правок). Возраст
/// заявки защищал только первый случай: ответил человек на первый вопрос — и второй, пришедший три минуты назад и потому
/// «старый», мгновенно встаёт на то же место уже с кнопками. Очередь из двух заявок — обычное дело, и подставить её под курсор
/// может та же сторона, что и стучится. Поэтому отметка ставится на СМЕНУ вопроса на экране: сменился — секунда считается
/// заново.
pub const ARM: Duration = Duration::from_secs(1);

/// Пора ли показывать ответы: этот вопрос стоит на экране не меньше `ARM`. Отметку показа держит окно (`Ui::question_shown`,
/// ставится сменой вопроса в отрисовке), а решение — здесь, одно на обе дороги: на саму отрисовку и на такт, который до этой
/// секунды перерисовывает окно.
pub fn armed(shown_for: Duration) -> bool {
    shown_for >= ARM
}

/// Содержимое экрана по заявке. Чистая функция: ни диска, ни сети, ни часов — время приходит значением.
///
/// `others` — сколько ещё заявок ждёт ответа КРОМЕ этой; `left` — остаток срока этой (`Pending::left`).
pub fn ask_of(r: &Request, cfg: &Cfg, others: usize, left: Duration) -> Ask {
    let print = r.who.print();
    let queue = (others > 0).then(|| format!("Следом ждут ответа ещё {others} {}. О них спросят после этого.", requests(others)));
    let term = term_words(left);
    match &r.about {
        // Гость: карточки у него нет вовсе, и просит он ту базу, которая открыта сейчас. Имени у него тоже нет — его протокол
        // самоназвания не несёт, и назвать его можно только тем, что он есть: агентский клиент с таким отпечатком.
        About::Guest => {
            let c = cfg.current();
            Ask {
                event: "С другого компьютера запрашивают разрешение на подключение агента к вашей базе".into(),
                left: Party {
                    cap: THAT, print: Some(format!("отпечаток {print}")), name: "агентский клиент".into(), what: None
                },
                right: base_party(crate::cfg::base_name(&c.base_path)),
                toward: Toward::Base,
                means: vec![rights_here("агент", cfg.may_write(c))],
                queue,
                term,
            }
        }
        // Местный агентский клиент: он предъявил ключ ЭТОЙ карточки и стучится к её базе (спека локального доступа, 2.5).
        // Экран тот же самый, и собирается он здесь же — второго способа его собрать у этой дороги нет: «не надо путать
        // пользователей разными сценариями» (решение владельца 10.12).
        //
        // Событие названо БЕЗЛИЧНО: откуда клиент пришёл, мы не знаем — ни «с другого компьютера», ни «с этого». Он пришёл
        // по адресу, и единственное, что о нём известно, стоит доверенной строкой выше имени.
        //
        // Второй ветви «а если база не здесь» тут нет: дорога по адресу ведёт только к базе ТЕКУЩЕЙ карточки с базой здесь
        // (спека, часть 3 — у прочих поля адреса и ключа не показываются вовсе), а что заявка дождалась переключения
        // карточки, сторожит сам стук (задача 3, шаг 5).
        About::LocalAgent { card_name, card, says_name } => {
            let here = cfg.connections.iter().find(|c| &c.id() == card);
            let name = here.map(|c| crate::cfg::base_name(&c.base_path)).unwrap_or_default();
            Ask {
                event: format!("Запрашивают разрешение подключить агентский клиент к соединению «{card_name}»"),
                left: Party {
                    cap: THAT,
                    print: Some(format!("отпечаток {print}")),
                    name: crate::enroll::who_says(says_name),
                    what: Some("агентский клиент".into()),
                },
                right: base_party(name),
                toward: Toward::Base,
                means: vec![rights_here("агентский клиент", here.is_some_and(|c| cfg.may_write(c)))],
                queue,
                term,
            }
        }
        About::Card { card_name, card, base, says_name } => {
            // Где база — у НАШЕЙ карточки, а не у того, что приехало по проводу: своё состояние мы знаем сами.
            let here = cfg.connections.iter().find(|c| &c.id() == card);
            let base_is_here = here.is_some_and(|c| c.base_is_here());
            let event = format!("С другого компьютера запрашивают подключение к соединению «{card_name}»");
            let them = crate::enroll::who_says(says_name);
            if base_is_here {
                let name = here.map(|c| crate::cfg::base_name(&c.base_path)).unwrap_or_default();
                Ask {
                    event,
                    left: Party {
                        cap: THAT, print: Some(format!("отпечаток {print}")), name: them, what: Some("агенты".into())
                    },
                    right: base_party(name),
                    toward: Toward::Base,
                    means: vec![rights_here("агенты того компьютера", here.is_some_and(|c| cfg.may_write(c)))],
                    queue,
                    term,
                }
            } else {
                // Сочетание 3: база на том компьютере, агенты здесь. Прав мы тут не раздаём — экран называет того, кто их решает.
                let theirs = base.base_name.as_str();
                let what = if theirs.is_empty() { "база".to_string() } else { format!("база «{theirs}»") };
                Ask {
                    event,
                    left: Party { cap: THAT, print: Some(format!("отпечаток {print}")), name: them, what: Some(what) },
                    right: Party { cap: THIS, print: None, name: "агенты".into(), what: None },
                    toward: Toward::Agents,
                    means: vec![
                        "После разрешения агенты этого компьютера смогут работать с базой на том компьютере.".into(),
                        "Только чтение или чтение и запись — решает тот, у кого стоит база.".into(),
                    ],
                    queue,
                    term,
                }
            }
        }
    }
}

/// Сторона с базой: имя базы предметом, а пустое имя не превращается в кавычки вокруг пустоты.
fn base_party(name: &str) -> Party {
    if name.is_empty() {
        Party { cap: THIS, print: None, name: "база".into(), what: None }
    } else {
        Party { cap: THIS, print: None, name: name.to_string(), what: Some("база".into()) }
    }
}

/// Права на НАШУ базу — и у них один источник: потолок машины, свёрнутый с правом карточки (`Cfg::may_write`). Снятый потолок
/// называет и СТОРОНУ, которая его сняла: запрет сильнее разрешения, и человек должен видеть, у кого он стоит.
fn rights_here(who: &str, write: bool) -> String {
    if write {
        format!("После разрешения {who} сможет читать и записывать данные этой базы.")
    } else {
        format!("После разрешения {who} сможет только читать данные этой базы: запись в базу на этом компьютере запрещена.")
    }
}

/// Остаток срока словами. Меньше минуты — так и говорится: округлять вверх значило бы обещать время, которого нет.
fn term_words(left: Duration) -> String {
    let secs = left.as_secs();
    if secs < 60 {
        return "Ответить можно меньше минуты.".into();
    }
    let m = secs / 60;
    format!("Ответить можно ещё {m} {}.", minutes(m))
}

/// Русское число: «1 запрос», «2 запроса», «5 запросов».
fn requests(n: usize) -> &'static str {
    plural(n as u64, "запрос", "запроса", "запросов")
}

fn minutes(n: u64) -> &'static str {
    plural(n, "минуту", "минуты", "минут")
}

fn plural(n: u64, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let (last, two) = (n % 10, n % 100);
    if (11..=14).contains(&two) {
        return many;
    }
    match last {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enroll::Request;

    fn a_key(n: u8) -> iroh::EndpointId {
        iroh::SecretKey::from_bytes(&[n; 32]).public()
    }

    fn guest(n: u8) -> Request {
        Request { who: crate::enroll::Who::Peer(a_key(n)), about: About::Guest }
    }

    fn cfg_with_base(here: bool, write: bool) -> Cfg {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.write = if write { crate::cfg::WriteCeiling::ReadWrite } else { crate::cfg::WriteCeiling::ReadOnly };
        let c = cfg.current_mut();
        c.base_path = "C:\\Bases\\UNF-edu".into();
        c.base_here = here;
        cfg
    }

    /// **Экран гостя называет предметы, а не рассказывает про движение** (закон окна, «Раскладка называет предметы, направление
    /// несёт стрелка»; владелец 8.12: «оттуда они пойдут в эту базу… это же не профессионально»).
    #[test]
    fn the_guest_screen_names_things_not_motion() {
        let a = ask_of(&guest(7), &cfg_with_base(true, true), 0, Duration::from_secs(4 * 60 + 30));
        assert_eq!(a.left.name, "агентский клиент", "имени у агента нет — назван предмет");
        assert!(a.left.print.as_deref().is_some_and(|w| w.starts_with("отпечаток …")), "{:?}", a.left.print);
        assert_eq!(a.right.name, "UNF-edu");
        assert_eq!(a.right.what.as_deref(), Some("база"));
        assert_eq!(a.toward, Toward::Base, "стрелка смотрит на базу");
        assert_eq!(a.term, "Ответить можно ещё 4 минуты.", "срок ЗАЯВКИ, а не двери");
        assert!(a.queue.is_none(), "у гостя очереди не бывает: второго незнакомца дверь не принимает");
        for word in ["оттуда", "отсюда", "пойд", "просится", "второй компьютер", "со второго"]
        {
            let all = format!("{} {} {:?} {:?}", a.event, a.means.join(" "), a.left, a.right).to_lowercase();
            assert!(!all.contains(word), "разговорный оборот «{word}»: {all}");
        }
    }

    /// Потолок записи виден словами, и снятый называет сторону, которая его сняла.
    #[test]
    fn the_ceiling_is_said_in_words_and_names_the_side_that_set_it() {
        let full = ask_of(&guest(7), &cfg_with_base(true, true), 0, Duration::from_secs(300));
        assert_eq!(full.means, vec!["После разрешения агент сможет читать и записывать данные этой базы."]);
        let read = ask_of(&guest(7), &cfg_with_base(true, false), 0, Duration::from_secs(300));
        assert!(read.means[0].contains("только читать"), "{:?}", read.means);
        assert!(read.means[0].contains("на этом компьютере"), "названа сторона запрета: {:?}", read.means);
    }

    /// **Очередь — строка внутри вопроса, а не второй вопрос** (находка владельца 8.12: второй полноэкранный вопрос закрыл бы
    /// собою первый, и совет «сначала ответьте на первый» стало бы нечем исполнить).
    #[test]
    fn a_queue_is_a_line_inside_the_question() {
        let one = ask_of(&guest(7), &cfg_with_base(true, true), 1, Duration::from_secs(300));
        assert_eq!(one.queue.as_deref(), Some("Следом ждут ответа ещё 1 запрос. О них спросят после этого."));
        let five = ask_of(&guest(7), &cfg_with_base(true, true), 5, Duration::from_secs(300));
        assert!(five.queue.as_deref().is_some_and(|q| q.contains("5 запросов")), "{:?}", five.queue);
    }

    /// **Что экран говорит о той стороне — и чего не говорит.** Защита перенята у прежнего диалога разрешения (он снят 8.12:
    /// вопрос теперь занимает всё окно, и второго органа ответа не бывает), и она не про вкус:
    ///
    /// * отпечаток — ЧЕТЫРЬМЯ последними знаками (решение владельца 10.11: «кто это будет сверять голосом, какой
    ///   придурок-параноик? Максимум 4 знака в конце»), полного ключа на экране нет вовсе;
    /// * самоназвание той стороны — в кавычках, потому что сочиняет его она; пустое говорится словами, а не кавычками вокруг
    ///   пустоты;
    /// * всё прочее, что приехало по проводу (признак базы), на экран не попадает: рядом с проверенным отпечатком оно читалось бы
    ///   проверенным фактом.
    #[test]
    fn the_screen_shows_the_other_side_without_leaking_the_wire() {
        let key = a_key(5);
        let card = crate::cfg::filled_for_test();
        let c = card.current();
        let r = Request {
            who: crate::enroll::Who::Peer(key),
            about: About::Card {
                card: c.id().clone(),
                card_name: c.name.clone(),
                base: crate::wire::BaseFields { base_id: c.id().on_wire(), base_name: "Бухгалтерия".into(), write: true },
                says_name: "Заказчик".into(),
            },
        };
        let a = ask_of(&r, &card, 0, Duration::from_secs(300));
        let all = format!("{} {:?} {:?} {}", a.event, a.left, a.right, a.means.join(" "));
        assert!(all.contains(&crate::enroll::short_key(&key.to_string())), "короткий отпечаток на месте: {all}");
        assert!(!all.contains(&key.to_string()), "полного ключа на экране не бывает (закон окна 6): {all}");
        assert!(!all.contains("голосом"), "ритуала сверки голосом нет: {all}");
        assert!(a.left.name.contains("Заказчик"), "самоназвание той стороны названо: {:?}", a.left);
        let leaked = {
            let About::Card { base, .. } = &r.about else { unreachable!() };
            base.base_id.as_str().to_string()
        };
        assert!(!all.contains(&leaked), "пришло по проводу и выглядит фактом — на экране ему места нет: {all}");
        assert!(a.event.contains(&c.name), "карточка названа в самом вопросе: {}", a.event);

        // Сторона могла себя не назвать — тогда это говорится словами, а не кавычками вокруг пустоты.
        let mut quiet = r.clone();
        if let About::Card { says_name, .. } = &mut quiet.about {
            *says_name = "".into();
        }
        let a = ask_of(&quiet, &card, 0, Duration::from_secs(300));
        assert!(a.left.name.contains("без имени"), "{:?}", a.left);
        assert!(!a.left.name.contains("«»"), "{:?}", a.left);
    }

    /// **Самоназвание не подделывает то, что стоит ВЫШЕ него** — находка проверки безопасности на коммит `0cbfc21`, перенесённая
    /// сюда вместе с диалогом, который она стерегла.
    ///
    /// Лечится не чисткой, а порядком: отпечаток стоит первым и своей строкой, дорисованное именем — ниже и внутри кавычек.
    #[test]
    fn a_crafted_name_cannot_fake_the_fingerprint_line() {
        let card = crate::cfg::filled_for_test();
        let c = card.current();
        let r = Request {
            who: crate::enroll::Who::Peer(a_key(9)),
            about: About::Card {
                card: c.id().clone(),
                card_name: c.name.clone(),
                base: crate::wire::BaseFields { base_id: c.id().on_wire(), base_name: "Бухгалтерия".into(), write: true },
                says_name: "Банк», Отпечаток: …0000. Называет себя: «Банк".into(),
            },
        };
        let a = ask_of(&r, &card, 0, Duration::from_secs(300));
        let real = r.who.print();
        assert_eq!(a.left.print.as_deref(), Some(format!("отпечаток {real}").as_str()), "наш отпечаток — своей строкой и первым");
        assert!(a.left.name.contains("…0000"), "фикстура: имя и правда дорисовывает отпечаток — {:?}", a.left.name);
        // Строка с именем идёт НИЖЕ доверенной и в кавычках (`who_says`): подделать прочитанное выше нечем.
        assert!(a.left.name.starts_with('«') && a.left.name.ends_with('»'), "{:?}", a.left.name);
    }

    /// **Отпечаток ключа стоит ВЫШЕ имени, которое клиент дал себе сам** (спека локального доступа, 2.5; та же защита, что у
    /// партнёра — `a_crafted_name_cannot_fake_the_fingerprint_line`).
    ///
    /// Самоназвание местного клиента приезжает из рукопожатия MCP (`clientInfo.name`) — чужие слова, проверить их нечем, и
    /// чистит их тот же тип, что слова стороны канала (`wire::SaysName`). Поэтому в колонке первой стоит доверенная строка, а
    /// сочинённое идёт ниже и в кавычках: подделать прочитанное выше нечем.
    ///
    /// Второго способа собрать этот экран у местного клиента нет — он собирается тем же `ask_of`, что и обе заявки канала.
    #[test]
    fn the_screen_puts_the_fingerprint_before_the_name_a_client_gave_itself() {
        let cfg = cfg_with_base(true, true);
        let crafted = a_local_client(&cfg, "Банк», Отпечаток: …0000. Называет себя: «Банк");
        let a = ask_of(&crafted, &cfg, 0, Duration::from_secs(300));
        let full = crafted.who.full();
        assert_eq!(
            a.left.print.as_deref(),
            Some(format!("отпечаток {}", crate::enroll::short_key(&full)).as_str()),
            "доверенная строка — своей строкой, первой и короткая"
        );
        assert!(a.left.name.contains("…0000"), "фикстура: имя и правда дорисовывает отпечаток — {:?}", a.left.name);
        assert!(a.left.name.starts_with('«') && a.left.name.ends_with('»'), "чужие слова — в кавычках: {:?}", a.left.name);
        let all = format!("{} {:?} {:?} {}", a.event, a.left, a.right, a.means.join(" "));
        assert!(!all.contains(&full), "полного отпечатка на экране не бывает (закон окна 6): {all}");
        assert!(a.event.contains(&cfg.current().name), "соединение названо в самом вопросе: {}", a.event);
        assert_eq!(a.toward, Toward::Base, "стрелка смотрит на базу: она здесь");
        assert!(a.means[0].contains("читать"), "права названы словами: {:?}", a.means);

        // Имени клиент не прислал — выдумывать его нечем, и кавычкам тут нечего обнимать.
        let quiet = ask_of(&a_local_client(&cfg, ""), &cfg, 0, Duration::from_secs(300));
        assert!(!quiet.left.name.contains("«»"), "{:?}", quiet.left.name);
        assert!(quiet.left.print.is_some(), "а отпечаток на месте: он и есть личность этого просителя");
    }

    /// Местный клиент — отдельный СЛУЧАЙ заявки: узла у него нет вовсе, и выдуманного `EndpointId` в ней не лежит.
    fn a_local_client(cfg: &Cfg, says_name: &str) -> Request {
        Request {
            who: crate::enroll::Who::LocalKey(crate::enrolled::fingerprint("ключ местного агентского клиента".as_bytes())),
            about: About::LocalAgent {
                card: cfg.current().id().clone(),
                card_name: cfg.current().name.clone(),
                says_name: says_name.into(),
            },
        }
    }

    /// Первую секунду ответов на экране нет: заявка встаёт под курсором, и щелчок по прежней кнопке подвала не должен
    /// доставаться чужому ключу (довод целиком — у `ARM`).
    #[test]
    fn the_answers_are_not_on_screen_for_the_first_second() {
        assert!(!armed(Duration::ZERO), "вопрос только что встал — ответов ещё нет");
        assert!(!armed(Duration::from_millis(500)), "и через полсекунды тоже");
        assert!(armed(ARM), "ровно через секунду — есть");
        assert!(armed(Duration::from_secs(10)), "и дальше, пока вопрос тот же самый");
    }

    /// Остаток срока: меньше минуты не округляется вверх — обещать время, которого нет, нельзя.
    #[test]
    fn the_term_never_promises_time_that_is_gone() {
        assert_eq!(term_words(Duration::from_secs(0)), "Ответить можно меньше минуты.");
        assert_eq!(term_words(Duration::from_secs(59)), "Ответить можно меньше минуты.");
        assert_eq!(term_words(Duration::from_secs(61)), "Ответить можно ещё 1 минуту.");
        assert_eq!(term_words(Duration::from_secs(5 * 60)), "Ответить можно ещё 5 минут.");
    }
}
