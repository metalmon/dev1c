// Оконная сборка: двойной щелчок не должен открывать чёрное окно консоли.
// Для команд консоль возвращает common::console::attach; в отладочной сборке
// она остаётся всегда.
#![cfg_attr(all(not(debug_assertions), feature = "gui"), windows_subsystem = "windows")]

//! 1c-connect: подключение машины с 1С к среде разработки. Лежит на флешке,
//! ничего не устанавливает. Без аргументов — окно и значок в трее, с
//! аргументами — команды; у любой есть `--dry-run`.

use anyhow::Result;
use clap::{Parser, Subcommand};
use common::kit::Kit;
use common::op::CleanLevel;
use common::{AlwaysDefault, Event, Prompt, Runner, StdinPrompt};
use one_c_connect::gate;
#[cfg(feature = "gui")]
use one_c_connect::gui::Start;
use one_c_connect::ops_host::{self, Ctx, McpServer};
use one_c_connect::{allow, cfg, control, enroll, flow, journal, licence, peer, peer_out, project, session, single_instance, verify};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "1c-connect",
    version = env!("CARGO_PKG_VERSION"),
    about = "Доступ агента к 1С: мост к инструментам и связь со второй стороной",
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true,
    help_template = "{about}\n\nИспользование: {usage}\n\nКоманды:\n{subcommands}\n\nКлючи:\n{options}"
)]
struct Cli {
    /// Показать эту справку.
    #[arg(short = 'h', long = "help", action = clap::ArgAction::Help, global = true)]
    help: Option<bool>,
    /// Показать версию программы.
    #[arg(short = 'V', long = "version", action = clap::ArgAction::Version)]
    version: Option<bool>,
    /// Печатать план действий и ничего не делать.
    #[arg(long, global = true)]
    dry_run: bool,
    /// Каталог комплекта (по умолчанию — рядом с программой, или ONEC_CONNECT_KIT).
    #[arg(long, global = true)]
    kit: Option<String>,
    /// Не задавать вопросов: значения по умолчанию.
    #[arg(short = 'y', long, global = true)]
    yes: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Состояние, без изменений.
    Status,
    /// Установить расширение mcp-1c в базу.
    Install,
    /// Снять расширение из базы и забыть отпечаток сервера.
    Uninstall,
    /// Поднять мост к инструментам; работает, пока не нажать Ctrl+C.
    Connect,
    /// Без окна: поднять сеанс и держать его до Ctrl+C/SIGTERM. Для стенда и
    /// другого автозапуска без рабочего стола.
    Serve,
    /// Мост на стандартный поток — для MCP-клиента в редакторе (Zed, pi), у
    /// которого на машине человека нет проброшенного порта рабочего места
    /// (спека «MCP в редакторе ставит и держит коннектор»).
    Mcp {
        /// Какой из двух наших серверов: `1c` (mcp-1c) или `vrunner` (vrunner-mcp).
        server: McpServer,
    },
    /// Выгрузить конфигурацию в src (cf_decompile) и отправить ветку в Gitea.
    Export {
        /// Сообщение коммита.
        #[arg(long, default_value = "выгрузка")]
        message: String,
    },
    /// Забрать свою ветку из Gitea и загрузить в базу (cf_load, инкрементом).
    Import,
    /// Проверки по фактам; отчёт — last-check.txt.
    Check,
    /// Сверить комплект с контрольными суммами.
    Verify,
    /// Собрать список контрольных сумм (при сборке поставки).
    Checksums,
    /// Напечатать образец 1c-connect.toml.
    Example,
    /// Выдать новый код подключения; прежний код этой карточки гаснет.
    Code {
        /// Имя карточки, как оно записано в настройках; без имени — текущая.
        card: Option<String>,
    },
    /// Подключиться по коду, выданному на том компьютере, и дождаться ответа.
    Dial {
        /// Код подключения — строка, которую выдали на той стороне.
        code: String,
        /// Имя карточки, которым звонить; без имени — текущая.
        card: Option<String>,
    },
    /// Обменять папку карточки с той стороной — то же, что кнопка «Синхронизировать папку» в окне.
    Sync {
        /// Имя карточки, чью папку обменять; без имени — текущая.
        card: Option<String>,
    },
    /// Пустить агента: открыть приём незнакомых агентских клиентов на срок гостевого входа и показать код для него — то же самое, что
    /// кнопка «Пустить агента» в карточке (закон 3 спеки интерфейса: командная строка умеет всё, что окно).
    Guest,
    /// Показать, кто просит разрешения подключиться.
    Requests,
    /// Разрешить подключение по заявке; готовую строку печатает `requests`.
    Allow {
        /// Отпечаток той стороны целиком — его печатает `requests` строкой «ответить».
        fingerprint: String,
        /// Имя карточки, если одна сторона просит разрешения сразу по нескольким; без имени заявка ищется по одному отпечатку.
        card: Option<String>,
    },
    /// Отклонить подключение по заявке; отпечаток и имя те же, что у `allow`.
    Decline {
        /// Отпечаток той стороны целиком — его печатает `requests` строкой «ответить».
        fingerprint: String,
        /// Имя карточки, если одна сторона просит разрешения сразу по нескольким; без имени заявка ищется по одному отпечатку.
        card: Option<String>,
    },
    /// Показать, кому разрешено подключаться; без имени — по всем карточкам.
    Peers {
        /// Имя карточки, как оно записано в настройках; без имени — все.
        card: Option<String>,
    },
    /// Забрать у одной стороны разрешение подключаться; готовую строку печатает `peers`.
    Revoke {
        /// Отпечаток той стороны целиком — его печатает `peers` строкой «отозвать».
        fingerprint: String,
        /// Имя карточки: разрешение принадлежит паре «карточка + сторона», и без имени отозвалось бы не то. Без него — это
        /// отзыв агентского клиента: у него карточки не бывает вовсе, и это НЕ «любое из них» (такого выбора команда не
        /// делает), а однозначно «это агент» (`control::Ask::Revoke`, там довод).
        card: Option<String>,
    },
    /// Переключить текущую карточку; без имени — список, текущая отмечена.
    Use {
        /// Имя карточки, как оно записано в настройках.
        name: Option<String>,
    },
}

/// Запуск окна: без аргументов (двойной щелчок) или `--tray` (автозапуск
/// при входе в систему, см. `crate::autostart`). Ни тому, ни другому консоль
/// не нужна — `console::attach` с одним аргументом выделил бы её, и при
/// каждом входе в Windows всплывало бы чёрное окно.
#[cfg(feature = "gui")]
fn gui_launch() -> Option<bool> {
    hidden_for_args(&std::env::args().collect::<Vec<_>>())
}

/// Тот же разбор отдельно от `std::env::args`, чтобы ответ «с окном или без» проверялся тестом.
#[cfg(feature = "gui")]
fn hidden_for_args(args: &[String]) -> Option<bool> {
    match args {
        [_] => Some(false),
        [_, a] if a == "--tray" => Some(true),
        _ => None,
    }
}

fn main() {
    #[cfg(feature = "gui")]
    let console = gui_launch().is_none();
    #[cfg(not(feature = "gui"))]
    let console = true;
    if console {
        common::console::attach();
    }
    if let Err(e) = run() {
        let text = format!("{e:#}");
        eprintln!();
        // Рамка одна на всю программу (`journal::stopped`): набранная команда, сообщение ОС и слова безоконной дороги говорят об
        // одном событии одними словами — закон окна, раздел «Журнал».
        eprintln!("{}", one_c_connect::journal::stopped(&text));
        // Узнанный отказ платформы — строкой ниже, тем же текстом, что окно
        // пишет в журнал: в терминале человек так же не должен отличать
        // ограничение по числу сеансов от поломки по виду сырого сообщения
        // (`onec_error`).
        if let Some(c) = one_c_connect::onec_error::explain(&text) {
            eprintln!("{}", one_c_connect::onec_error::hint_line(c));
        }
        std::process::exit(1);
    }
}

/// `cfg` приходит уже загруженным — вызывающий (`run`) сам решает, каким
/// путём: `Cfg::load` с отказом на чужом шифртексте или `Cfg::load_unchecked`
/// без него (см. комментарий в `run` про разбор команд на «смотрят» и
/// «пользуются»). Здесь выбора нет и не может быть: один общий `Ctx` на все
/// подкоманды, кроме `example`/`mcp`.
fn make_ctx(kit: Kit, mut cfg: cfg::Cfg, dry_run: bool, yes: bool) -> Ctx {
    // Круг исправления задачи 1 плана «тонкий срез ценности»: без этого
    // `ctx.cfg.base_url()`/`verify` называли бы выведенный порт, а httpd
    // слушал бы ВЫБРАННЫЙ (`publication::Paths::of`) — агент шёл бы по
    // старому адресу и получал молчание.
    ops_host::settle_chosen_ports(&mut cfg, &kit);
    let k = kit.clone();
    let sink = Arc::new(move |e: Event| {
        if k.journal(&e) {
            return;
        }
        match e {
            Event::Ok(t) => println!("  [ ok ] {t}"),
            Event::Warn(t) => println!("  [ !! ] {t}"),
            Event::Fail(t) => println!("  [FAIL] {t}"),
            Event::Say(t) => println!("{t}"),
            Event::Progress(p) => println!("== {}", p.phase.title()),
            Event::Command(_) | Event::Output { .. } => {}
        }
    });
    let prompt: Box<dyn Prompt> = if yes { Box::new(AlwaysDefault) } else { Box::new(StdinPrompt) };
    Ctx { kit, cfg, dry_run, sink, prompt }
}

fn run() -> Result<()> {
    // Без аргументов — окно: так программу запускают двойным щелчком.
    // Сборка без окна показывает состояние — самое безобидное из возможного.
    // `--tray` не попадает в `Cli`: это скрытый старт автозапуском при входе
    // в систему (см. `crate::autostart`), проверяется до `Cli::parse()`, как
    // и `len() == 1`.
    #[cfg(feature = "gui")]
    if let Some(hidden) = gui_launch() {
        // Своей работы у ветви нет ни строки, и это не причёсывание: человек у окна увидит отказ, только если тот уйдёт общим
        // путём, а путь начинается за этим вызовом. Прежде здесь стояли две строки подготовки, и их `?` нёс отказ в `main`, то
        // есть в несуществующую консоль — молчаливый выход с кодом 1 (находка ревью круга 1 задачи 8). Сторож —
        // `tests::the_window_branch_hands_the_whole_start_to_one_path`.
        return one_c_connect::gui::launch_window(hidden);
    }
    let cli = Cli::parse();
    // `wire_state` разводит чтение и запись: из комплекта читаем, своё пишем
    // в состояние пользователя — в образе комплект общий и только для
    // чтения. Явный `--kit` этого не касается: он значит «вот этот комплект
    // целиком», и состояние остаётся в нём — иначе прогон на отдельном
    // комплекте читал бы и писал настоящее состояние человека.
    let kit = match &cli.kit {
        Some(p) => Kit::at(p),
        None => ops_host::wire_state(Kit::discover("ONEC_CONNECT_KIT")?),
    };
    // `example` печатает образец настроек и каталога состояния не трогает —
    // значит и отказа за него не получает (пункт 2 ревью целого). Решение
    // круга 4 было «отказ там, где каталог нужен, а не гейтом на старте», и
    // на Windows так и вышло само (`state_is_kit` истинно, отказывать не за
    // что), а на Linux состояние выведено из среды — и гейт стоял здесь,
    // валя ровно ту команду, ради которой его и разбирали. Остальным
    // подкомандам каталог состояния нужен на самом деле (журнал, замок,
    // отчёт проверки, сервер MCP), и отказ словами им положен — поэтому
    // проверка не убрана, а сдвинута за этот возврат.
    if let Some(Cmd::Example) = cli.cmd {
        print!("{}", cfg::EXAMPLE);
        return Ok(());
    }
    ops_host::ensure_state(&kit)?;
    // Тот же `kit`, что считал выше (`--kit`/`ONEC_CONNECT_KIT`/рядом с
    // программой) — свой второй `Kit::discover` внутри `run_mcp` был бы
    // другим комплектом: другой файл признака разрешения, другой журнал,
    // замок не по тому каталогу, что у окна (находка ревью задачи 3,
    // Important 1). Свой журнал файлом (ни строки в stdout — та труба занята
    // протоколом MCP), свои проверки срока и холодного замка — `ctx`/
    // `--dry-run`/`--yes` подкоманде не нужны, редактор поднимает её без них.
    if let Some(Cmd::Mcp { server }) = cli.cmd {
        return ops_host::run_mcp(server, kit);
    }
    let cmd = cli.cmd.unwrap_or(Cmd::Status);
    // Команды, которые только смотрят и рассказывают (`status`, `check`,
    // `verify`, `checksums`), не имеют права отказать на чужом шифртексте —
    // человек теряет диагностику ровно тогда, когда она нужнее всего (ревью
    // задачи 2, «Решение владельца»): `load_unchecked`, непрочитанный пароль
    // остаётся фактом в `Cfg::undecryptable`, а не отказом. Команды, которые
    // пароль ИСПОЛЬЗУЮТ — ходят в базу, SSH, Gitea (`connect`, `serve`,
    // подкоманда `mcp` — та и так на `Cfg::load` отдельной веткой выше,
    // `export`, `import`, `install`, `uninstall`) — остаются на `Cfg::load` и
    // отказывают как раньше: молчать там, где без пароля ничего не выйдет,
    // было бы хуже открытого текста.
    // `code` и `dial` — тоже сюда, и не поблажкой: пароля они не используют вовсе (вся их работа — вопрос к управляющему каналу), а
    // отказать им на чужом шифртексте значило бы, что человек не может ни выдать код, ни позвонить ровно тогда, когда настройки
    // переехали с другой машины, — то есть в первый же день работы по ним.
    // `requests`, `allow` и `decline` — туда же и по тому же доводу, что `code` и `dial`: вся их работа — вопрос к управляющему каналу,
    // пароля они не используют вовсе, а отказать им на чужом шифртексте значило бы, что человек не может ответить на заявку ровно
    // тогда, когда настройки переехали с другой машины.
    // `peers` и `revoke` — по тому же доводу, и для `revoke` он весомее прочих: отказать в ОТЗЫВЕ разрешения из-за непрочитанного
    // пароля значило бы оставить доступ у того, у кого человек его прямо сейчас забирает.
    // `guest` — тем же доводом, что `code`: вся его работа — вопрос к управляющему каналу («Пустить агента»), пароля он не
    // использует вовсе.
    let read_only = matches!(
        cmd,
        Cmd::Status
            | Cmd::Check
            | Cmd::Verify
            | Cmd::Checksums
            | Cmd::Use { .. }
            | Cmd::Code { .. }
            | Cmd::Dial { .. }
            | Cmd::Sync { .. }
            | Cmd::Guest
            | Cmd::Requests
            | Cmd::Allow { .. }
            | Cmd::Decline { .. }
            | Cmd::Peers { .. }
            | Cmd::Revoke { .. }
    );
    // **Отказ чтения у долгоживущих команд обязан оставить СЛЕД НА ДИСКЕ, а не только слова в консоль** (ruling ведущего, второй
    // круг ревью 6.3; замер: до этой правки такой отказ давал НОЛЬ строк журнала).
    //
    // Чем опасен случай, и он уже был замерен владельцем 24.11 на соседнем отказе: `serve` сказал всё верно в консоль, ушёл с кодом
    // 1, а в журнале не было ни строки — и тому, кто поднял `serve` задачей планировщика, искать беду было негде. Та же дыра жила
    // здесь, этажом выше: подъём журналит свои отказы (`gui::launch`, `serve`/`connect` ниже), а отказ ЧТЕНИЯ случается раньше них
    // всех — `ctx` ещё нет, и журналить было некому.
    //
    // **Печатаются слова по-прежнему ОДНИМ местом** (`main`, рамка `journal::stopped`): здесь только след, без второй печати той же
    // строки — запрет на двойное произнесение тот же, что у `say_aloud`.
    //
    // Разряд команд — те, у кого человека у экрана может не быть вовсе: `serve` и `connect`. Остальные набирают руками и читают
    // отказ там же, где набрали; писать им в журнал значило бы засорять его тем, что уже прочитано.
    let cfg = {
        let read = if read_only { cfg::Cfg::load_unchecked(&kit) } else { cfg::Cfg::load(&kit) };
        match read {
            Ok(c) => c,
            Err(e) => {
                if matches!(cmd, Cmd::Serve | Cmd::Connect) {
                    journal::record_stop(&kit, &format!("{e:#}"));
                }
                return Err(e);
            }
        }
    };
    let ctx = make_ctx(kit, cfg, cli.dry_run, cli.yes);
    let ops = ops_host::host();
    // Срок заглушки лицензии вышел — разовые команды, меняющие машину, не
    // работают (спека, п. 9). `status`, `check` и `example` остаются: человеку
    // надо чем-то показать поддержке. `connect`/`serve` тоже поднимаются —
    // отказывает мост на каждый вызов агента, с тем же текстом.
    if matches!(cmd, Cmd::Install | Cmd::Uninstall | Cmd::Export { .. } | Cmd::Import)
        && matches!(licence::state_now(), licence::State::Expired)
    {
        anyhow::bail!("{}", licence::REFUSAL);
    }
    match cmd {
        Cmd::Example => unreachable!(),
        Cmd::Mcp { .. } => unreachable!(),
        Cmd::Status => {
            println!("Комплект: {}", ctx.kit.root.display());
            println!("Соединение: {}", ctx.cfg.current().name);
            // `status` смотрит и рассказывает (`Cfg::load_unchecked` выше),
            // а не отказывает на чужом шифртексте — но молчать про это тоже
            // нельзя: это и есть диагностика, за которой человек сюда пришёл.
            if !ctx.cfg.undecryptable.is_empty() {
                println!("  [ !! ] {}", cfg::undecryptable_message(&ctx.cfg.undecryptable));
            }
            // Находки разбора — по той же причине и тем же видом строки:
            // `status` читает `load_unchecked` и обязан рассказать то, на чём
            // `serve`/`connect` отказали бы (круг починки 1, A и D).
            for note in &ctx.cfg.read_notes {
                println!("  [ !! ] {note}");
            }
            // Ушедшие ключи — сведение, а не находка: программа работает, а строки в файле просто больше никто не читает.
            for note in &ctx.cfg.gone_keys() {
                println!("  [info] {note}");
            }
            println!();
            for (id, title, st) in common::run::status(&ctx, &ops) {
                println!("  {:<16} {:<26} {}", id, title, st.label());
            }
            println!();
            // Управляющий канал — последней строкой и первым клиентом: всё выше прочитано с диска и печатается всегда, а здесь впервые говорит ЖИВОЙ экземпляр. Разница названа словами нарочно: иначе человек не поймёт, свежее он видит или лежалое — а `status` он набирает ровно за этим.
            // Единственный вопрос, который `ask` пропускает к ЛЮБОМУ комплекту (там и довод): про чужой комплект `status` обязан рассказать, а не отказать — за этим его и набирают.
            match control::ask(&ctx.kit, control::Ask::Status) {
                // Слова — в `control::status_lines` и только там: там же их проверяет тест, который держит разницу «о связи пока не сообщает» и «связей нет». Карточка без состояния контракта своей строки не получает вовсе — так же, как в списке окна (`contract::contract_word` отдаёт `None`), и слова за неё канал не выдумывает.
                Ok(control::Answer::Status(v)) => {
                    for line in control::status_lines(&v, &ctx.kit) {
                        println!("{line}");
                    }
                }
                // Слова отказа — те самые, что живут в `control::NO_BACK_END`; второй их формулировки здесь нет.
                // Без своей точки после `{why}`: слова отказов кончаются по-разному, и приписанная тут точка однажды уже встала второй подряд (находка ревью круга 2).
                Err(why) => println!("{why}\nПоказанное выше прочитано с диска."),
                // Ответ не на тот вопрос — разные сборки по эту и ту сторону канала. Для `status` это не повод падать: всё, что он прочитал с диска, уже напечатано, и строкой ниже сказано, почему живой здесь не ответил.
                Ok(_) => println!("{}", control::WRONG_ANSWER),
            }
            println!();
            println!("Установить: 1c-connect install. Подключиться: 1c-connect connect. Выгрузить из 1С: 1c-connect export.");
        }
        Cmd::Install => {
            // Выводимые значения считаются один раз — здесь, при настройке, и
            // уезжают в toml; дальше правда только в файле (спека, «программа
            // не выдумывает адресов»). Дописываются до операций: их состояние
            // считается уже по записанному — в сухом прогоне тоже, иначе план
            // показывал бы «адрес среды не задан» там, где установка его сама
            // и запишет (находка ревью задачи 35).
            let mut ctx = ctx;
            let wrote = ops_host::write_derived_fields(&ctx.kit, &mut ctx.cfg, ctx.dry_run)?;
            if !wrote.is_empty() {
                let what = if ctx.dry_run { "будет записано" } else { "записано" };
                ctx.ok(format!("в {} {what}: {}", cfg::FILE, wrote.join(", ")));
            }
            common::run::apply_all(&ctx, &ops, None, false)?;
            if !ctx.dry_run {
                println!();
                check(&ctx)?;
            }
        }
        Cmd::Uninstall => {
            let ext = ops.iter().find(|o| o.id() == "host.extension").expect("extension op");
            for a in ext.revert(&ctx, CleanLevel::Stack).unwrap_or_default() {
                println!("   · {}", a.0);
            }
            if ctx.dry_run {
                println!("План напечатан, на машине ничего не менялось.");
                return Ok(());
            }
            if !ctx.prompt.confirm("Снять расширение из базы?", false) && !cli.yes {
                println!("Отменено.");
                return Ok(());
            }
            ext.revert_apply(&ctx, CleanLevel::Stack)?;
        }
        // Отказ ПОДЪЁМА у долгоживущих подкоманд ложится на диск — та же рамка, что печатает `main`, и тот же довод, что у окна
        // (`gui::seen_by_the_person`): журнал прикладывают к обращению в поддержку, а консоли у запуска планировщиком потом нет.
        // Печать остаётся за `main` одна: второй раз те же слова человеку не повторяются.
        Cmd::Connect => connect(&ctx).inspect_err(|e| journal::record_stop(&ctx.kit, &format!("{e:#}")))?,
        // `serve` — тот же бек, которому сказали не открывать окно при старте (спека, раздел 4): не отдельная программа и не
        // урезанная. Значок, замок (он же управляющий канал), узел, публикация и сеанс у него те же самые, потому что путь подъёма
        // один — `gui::launch`; чем именно он разнится с двойным щелчком, названо вариантом `Start::Serve` целиком (шесть отличий,
        // см. его докстроку), а не условием на месте. Второго пути (своего `acquire`, своего сеанса) здесь больше нет: это была
        // «две меры на один вопрос» на уровне процесса.
        //
        // Сборка без окна идёт прежним путём `fn serve` ниже: значка там нет и быть не может, и спека разрешает это единственным
        // случаем — «машина без рабочего стола».
        #[cfg(feature = "gui")]
        Cmd::Serve => return one_c_connect::gui::launch(ctx.kit.clone(), Start::Serve),
        #[cfg(not(feature = "gui"))]
        Cmd::Serve => serve(&ctx).inspect_err(|e| journal::record_stop(&ctx.kit, &format!("{e:#}")))?,
        Cmd::Export { message } => {
            let t = flow::export(&ctx, &message, &project::NEVER).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{t}");
        }
        Cmd::Import => {
            let t = flow::import(&ctx, &project::NEVER).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{t}");
        }
        Cmd::Check => check(&ctx)?,
        Cmd::Verify => {
            let r = common::integrity::verify(&ctx.kit, |i, n, p| println!("  {i}/{n} {p}"))?;
            for e in r.entries.iter().filter(|e| e.state != common::integrity::FileState::Ok) {
                println!("  [FAIL] {}: {:?}", e.path, e.state);
            }
            anyhow::ensure!(r.ok(), "комплект повреждён — скопируйте его заново");
            println!("Комплект цел.");
        }
        Cmd::Checksums => {
            let n = common::integrity::write_list(&ctx.kit, |p| println!("  {p}"))?;
            println!("Записано {n} сумм в checksums.txt");
        }
        Cmd::Use { name } => use_card(&ctx, name.as_deref())?,
        Cmd::Code { card } => issue_code(&ctx, card)?,
        Cmd::Dial { code, card } => dial(&ctx, code, card)?,
        Cmd::Sync { card } => sync_folder(&ctx, card)?,
        Cmd::Guest => let_agent_in(&ctx)?,
        Cmd::Requests => show_requests(&ctx)?,
        Cmd::Allow { fingerprint, card } => answer_request(&ctx, &fingerprint, card, control::Said::Allow)?,
        Cmd::Decline { fingerprint, card } => answer_request(&ctx, &fingerprint, card, control::Said::Deny)?,
        Cmd::Peers { card } => show_peers(&ctx, card)?,
        Cmd::Revoke { fingerprint, card } => revoke_peer(&ctx, card, fingerprint)?,
    }
    Ok(())
}

/// Подкоманда `code`: КЛИЕНТ управляющего канала и ничего не поднимает (закон 2 спеки). Живого нет — те же слова, что печатает `status`
/// (`control::NO_BACK_END`), и ненулевой код: в отличие от `status`, этой команде отсутствие живого значит «сделать не удалось».
///
/// Выдаёт ВСЕГДА новый и гасит прежний — то же, что кнопка «Выдать новый код»: строки уже выданного кода нет нигде, кроме памяти живого,
/// и показать её набранная команда не может (см. `control::Ask::Code`). Оговорка к «слепому» коду печатается ПЕРЕД самим кодом, видом
/// находки (`[ !! ]`), как её печатают остальные подкоманды.
fn issue_code(ctx: &Ctx, card: Option<String>) -> Result<()> {
    let answer = control::ask(&ctx.kit, control::Ask::Code { card }).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Code(issued) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    let issued = issued.map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(note) = issued.note {
        println!("  [ !! ] {note}");
    }
    println!("Код подключения: {}", issued.code);
    println!("Передайте его тому, кто подключается; он одноразовый и живёт сутки.");
    Ok(())
}

/// Подкоманда `dial`: тот же клиент канала, и он ЖДЁТ исхода, а не возвращается сразу (решение ведущего) — человеку в консоли нужен
/// ответ, а не обещание. Ждать приходится столько, сколько ждёт человека у чужого экрана сам разговор (`control::Ask::wait`).
///
/// Слова исхода — у зачисления (`control::dialled_words`), второго словаря здесь нет. Не зачислили — это «не сделано»: причина названа, код
/// возврата не ноль, и повторять за человека мы не берёмся (код одноразовый — повтор по нему получил бы тот же отказ).
fn dial(ctx: &Ctx, code: String, card: Option<String>) -> Result<()> {
    let name = card.clone().unwrap_or_else(|| ctx.cfg.current().name.clone());
    println!("Подключаюсь по «{name}»; ответа ждём до {} минут — на той стороне вопрос задают человеку.", DIAL_MINUTES);
    let answer = control::ask(&ctx.kit, control::Ask::Dial { code, card }).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Dialled(out) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    let text = control::dialled_words(&name, &out.map_err(|e| anyhow::anyhow!("{e}"))?).map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("{text}");
    Ok(())
}

/// Подкоманда `sync`: тот же клиент канала, что `dial`, и так же ЖДЁТ исхода — человеку в консоли нужен ответ, а не обещание.
///
/// Делает обмен живой экземпляр (окно или `serve`), а не эта команда: канал живёт у него, и второй держатель того же канала был бы
/// вторым пробиванием NAT. Своих слов у команды нет вовсе — и удачу, и отказ произносит `control::sync_for`.
fn sync_folder(ctx: &Ctx, card: Option<String>) -> Result<()> {
    let answer = control::ask(&ctx.kit, control::Ask::Sync { card }).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Done(said) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    println!("{}", said.map_err(|e| anyhow::anyhow!("{e}"))?);
    Ok(())
}

/// Подкоманда `guest`: тот же клиент канала, что `code` и `dial`, — и то же самое, что кнопка «Пустить агента» в карточке (закон 3
/// спеки интерфейса: командная строка умеет всё, что окно). Приём и код агента печатает `control::let_agent_in_for` через ответ
/// канала; своих слов у команды нет — второй словарь на то же самое заводить незачем.
fn let_agent_in(ctx: &Ctx) -> Result<()> {
    let answer = control::ask(&ctx.kit, control::Ask::Guest).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Done(said) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    println!("{}", said.map_err(|e| anyhow::anyhow!("{e}"))?);
    Ok(())
}

/// Подкоманда `requests`: тот же клиент канала, что `code` и `dial`, и ничего не поднимает. Заявки живут в памяти ЖИВОГО экземпляра —
/// на диске их нет и быть не может, — поэтому без него это «сделать не удалось», а не пустой список: пустота тут читалась бы как
/// «никто не просит», и человек на живом прогоне спокойно ждал бы звонка, на который уже некому ответить.
///
/// Слова списка — в `control::request_lines` и только там: там же их проверяет тест.
fn show_requests(ctx: &Ctx) -> Result<()> {
    let answer = control::ask(&ctx.kit, control::Ask::Requests).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Requests(list) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    for line in control::request_lines(&list.map_err(|e| anyhow::anyhow!("{e}"))?) {
        println!("{line}");
    }
    Ok(())
}

/// Подкоманды `allow` и `decline`: решение ЧЕЛОВЕКА уезжает в тот разговор, который его ждёт.
///
/// Двух подкоманд, а не одной с ключом, нарочно: автоматического разрешения в продукте нет (закон 6 спеки), и набрать «разрешить всё»
/// здесь нечем — каждый ответ называет свою заявку отпечатком, тем самым, что человек сверил голосом, и при надобности именем
/// карточки: ключ заявки — пара, потому что одна сторона законно просит разрешения сразу по нескольким.
///
/// Слова исхода — у окна (`enroll::answered` через `control::answer_for`), второго словаря здесь нет. Не отдали ответ — это «не
/// сделано»: причина названа, код возврата не ноль.
fn answer_request(ctx: &Ctx, fingerprint: &str, card: Option<String>, said: control::Said) -> Result<()> {
    let asked = control::Ask::Answer { fingerprint: fingerprint.to_string(), card, said };
    let answer = control::ask(&ctx.kit, asked).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Done(said) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    println!("{}", said.map_err(|e| anyhow::anyhow!("{e}"))?);
    Ok(())
}

/// Подкоманда `peers`: тот же клиент канала, что `requests`, и ничего не поднимает. Книга допуска лежит на диске, но спрашивается
/// у живого — рядом стоит `revoke`, которому без живого не обойтись (отзыв рвёт поток той стороны), а список и отзыв человек читает и
/// набирает подряд: дай им разные источники, и скопированная строка однажды будет не о том, что сейчас в книге.
///
/// Слова списка — в `control::peer_lines` и только там: там же их проверяет тест. Имя карточки едет туда же, чтобы пустой ответ знал, о
/// чём спрашивали.
fn show_peers(ctx: &Ctx, card: Option<String>) -> Result<()> {
    let asked = card.clone();
    let answer = control::ask(&ctx.kit, control::Ask::Peers { card }).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Peers(list) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    for line in control::peer_lines(&list.map_err(|e| anyhow::anyhow!("{e}"))?, asked.as_deref()) {
        println!("{line}");
    }
    Ok(())
}

/// Подкоманда `revoke`: забрать у одной стороны разрешение — то же дело, что кнопка «Отозвать разрешение» в карточке, и те же слова
/// (`enrolled::revoked_words`/`let short = …` через `control::revoke_for`).
///
/// Адрес партнёра — ПАРА: отпечаток и имя карточки, обе половины обязательны (`control::Ask::Revoke`, там довод целиком). Адрес
/// агентского клиента — ОДИН отпечаток: карточки у него не бывает вовсе, и `card: None` здесь значит ровно это, а не «любую из
/// карточек» (такого выбора команда не делает). Не отозвали — это «не сделано»: причина названа, код возврата не ноль, тем же
/// правилом, что у `allow`.
fn revoke_peer(ctx: &Ctx, card: Option<String>, fingerprint: String) -> Result<()> {
    let answer = control::ask(&ctx.kit, control::Ask::Revoke { card, fingerprint }).map_err(|e| anyhow::anyhow!("{e}"))?;
    let control::Answer::Done(said) = answer else { anyhow::bail!("{}", control::WRONG_ANSWER) };
    println!("{}", said.map_err(|e| anyhow::anyhow!("{e}"))?);
    Ok(())
}

/// Во что обходится человеку ожидание звонка — минутами, для одной строки предупреждения. Выводится из той же единственной меры
/// (`control::DIAL_WAIT`), а не набирается числом и не складывается заново из сроков зачисления: второе выражение той же меры — это уже
/// вторая мера, сколько бы они ни совпадали сегодня.
///
/// Округление ВВЕРХ, и это не мелочь (находка ревью круга 1): 330 секунд — это пять с половиной минут, а обещанные «до 5 минут» зовут
/// человека к Ctrl+C раньше, чем придёт ответ. Строка про ожидание врать в меньшую сторону не вправе.
const DIAL_MINUTES: u64 = control::DIAL_WAIT.as_secs().div_ceil(60);

/// Подкоманда `use`: без имени — список карточек (`Cfg::cards_overview`,
/// текст человеку). С именем — переключение: `Cfg::switch_current` сперва
/// проверяет имя В ПАМЯТИ (отказ со списком имён, если такого нет), а запись
/// на диск идёт тем же приёмом, что `gui::save::save_tray_key` — читаем файл
/// заново, правим ОДИН корневой ключ `current` (`common::toml_render::set` с
/// пустым именем секции — решение задачи 1 брифа), остальной файл не трогаем.
/// Пароли этот путь не касается вовсе: `current` не несёт секрета, и второй
/// проверки (как у `write_checked`) здесь не нужно.
fn use_card(ctx: &Ctx, name: Option<&str>) -> Result<()> {
    let Some(name) = name else {
        println!("{}", ctx.cfg.cards_overview());
        return Ok(());
    };
    // Проверка имени — на том же `Cfg`, что прочитан командой (список
    // карточек оттуда), но запись на диск идёт по тексту файла, не по
    // этому `Cfg` целиком — тем же доводом, что у `set_current`
    // (`cfg.rs`): между чтением и записью человек может успеть править файл
    // руками.
    let mut cfg = ctx.cfg.clone();
    let path = ctx.kit.state_path(cfg::FILE);
    // Файл спрашивает ОДНА мера на всю программу (`cfg::require_file`) — она же его и заводит. Своя `ensure!` тем же текстом
    // стояла здесь до 1.1.2027: вторая мера на тот же вопрос, главный разряд дефектов этого проекта, — и с заведением файла
    // программой она к тому же врала, советуя сделать руками сделанное.
    cfg::require_file(&ctx.kit)?;
    let text = std::fs::read_to_string(&path).map_err(|e| anyhow::anyhow!("{}: файл не прочитан — {e}", path.display()))?;
    // Перевод желания на язык старых настроек — ОДНО место на программу, и живёт оно рядом с переходником, который это желание
    // читает (`access::connect_my_agents_to`). Своей правки корневого ключа у подкоманды больше нет: она была второй.
    let text = one_c_connect::access::connect_my_agents_to(&mut cfg, &text, name).map_err(|e| anyhow::anyhow!("{e}"))?;
    common::kit::write_text(&path, &text).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    println!("Агенты подключены к базе «{name}».");
    Ok(())
}

fn check(ctx: &Ctx) -> Result<()> {
    println!("Проверка:");
    // `check` смотрит и рассказывает (`Cfg::load_unchecked` в `run`), а не отказывает на чужом шифртексте. До ревью задачи 7 (Important 2) находка печаталась здесь отдельным `println!` МИМО набора фактов — отчёт (`last-check.txt`), который человек прикладывает к обращению, о ней молчал. Теперь это обычный факт набора (`verify::undecryptable_fact`, через `verify::run` ниже) — печатать её второй раз отдельной строкой не нужно. У `install`, который зовёт `check` тем же путём, список `undecryptable` всегда пуст: он сам на `Cfg::load` и отказал бы раньше.
    // Командная строка (`check`, и `install` сразу за установкой) портов
    // рабочего места не занимает: занятый порт для неё — сведение, а не
    // провал (спека, «порты важны там, где мы их занимаем»).
    let checks = verify::run(ctx, verify::PortUse::WeDont);
    common::check::print(&checks);
    let (p, f) = common::check::summary(&checks);
    let path = ctx.kit.state_path("last-check.txt");
    let text = common::check::render("1c-connect", env!("CARGO_PKG_VERSION"), &verify::cfg_for_report(&ctx.cfg), &checks);
    common::kit::write_text(&path, &text)?;
    println!();
    println!("Пройдено {p}, провалено {f}. Отчёт: {}", path.display());
    anyhow::ensure!(f == 0, "проверка не пройдена");
    Ok(())
}

/// Снимает признак разрешения (`allow::write(.., false)`) любым путём, каким `connect`/`serve` выходят — в т.ч. через `?`: `Drop`, а не строка на каждый возврат, иначе ранний отказ (например, `tokio::runtime::Runtime::new()`) оставлял бы на диске «on» от процесса, которого уже нет.
struct OffOnExit<'a>(&'a Kit);

impl Drop for OffOnExit<'_> {
    fn drop(&mut self) {
        let _ = allow::write(self.0, false);
    }
}

/// Узел этой машины и проводка от него к сеансу — для долгоживущей подкоманды (`connect`, `serve`).
///
/// Связь со второй стороной держит узел (`peer::start`), а не окно, и поднимает его всякий, кто держит сеанс. До задачи 4 плана
/// «Сопряжение переезжает в бек» узел жил только в окне, и сторона без базы отказывала словами «связь с ним держит окно программы»
/// — отказ был правдой ровно потому, что здесь узла никто не поднимал.
///
/// Ручку узла возвращаем наружу, и держать её обязан вызывающий до самого конца: когда база ЗДЕСЬ, проводка уходит в `Toward::Child`
/// и замыкание с узлом внутри умирает — а узел нужен как раз в этом сочетании, чтобы принимать вызовы ТОЙ стороны.
///
/// События узла идут человеку в консоль (`ctx.sink`, тот же вид строк, что у остальных подкоманд) и на диск (`journal::say`, тот же
/// файл и тот же вид, что у окна). Состояние потока карточки (`Out::Flow`) здесь молчит: показывать его некому, экрана у этой сборки
/// нет.
///
/// `requests` — куда класть заявки на зачисление (`Out::Enroll`). Список один и тот же, что отдан управляющему каналу: его и спросят
/// набранным `1c-connect requests`, ей и ответят `allow`/`decline` (задача 7 плана) — так идёт живой прогон на машине без окна.
/// Необязательным этот список не бывает: зовущих здесь двое, `connect` и `serve`, и канал держат оба, значит показать заявку умеют
/// оба. Поднять узел и уронить пришедшую заявку молча — не поведение, а недоделка: уронённый канал значит для разговора «человек не
/// решил», и та сторона получает это вместо вопроса человеку.
///
/// `Err` — ключ этой машины не открылся, и подкоманда на этом кончается: без своей личности она не умеет ни сопрягаться, ни звонить,
/// ни ответить второй стороне (довод целиком в `peer::start`). Слова печатает `main` — «Остановлено: …», — и код уходит ненулевой.
fn peer_wiring(ctx: &Ctx, requests: &enroll::Requests) -> anyhow::Result<(peer::Peer, session::Wiring)> {
    let serving = session::Serving::default();
    let (out_tx, mut out_rx) = futures::channel::mpsc::unbounded::<peer_out::Out>();
    // Ключ этой машины не открылся — подкоманда отказывает словами и ненулевым
    // кодом (`main` печатает «Остановлено: …»), а не живёт без личности: довод
    // в докстроке `peer::start`. Читается он ЗДЕСЬ, а не внутри: узел без ключа
    // поднять нельзя по подписи, и отказ рождается там, где его есть куда
    // отдать.
    let secret = one_c_connect::node::key(ctx.kit.state()).map_err(|e| anyhow::anyhow!(e))?;
    let node = peer::start(&ctx.kit, out_tx, serving.clone(), secret);
    let waiting = requests.clone();
    let (kit, sink, requests) = (ctx.kit.clone(), ctx.sink.clone(), requests.clone());
    std::thread::spawn(move || {
        futures::executor::block_on(async move {
            use futures::StreamExt;
            while let Some(out) = out_rx.next().await {
                match out {
                    peer_out::Out::Say(e) => {
                        journal::say(&kit, &e);
                        sink(e);
                    }
                    // Заявка кладётся в общий список — тот самый, который спрашивает управляющий канал. Правило приёма (вытеснение
                    // повтора, очередь чужой стороны) живёт в `Requests::take`, одно на окно и на эту подкоманду.
                    //
                    // И о ней ГОВОРИТСЯ — обеими дорогами, какими здесь вообще говорят (Important 3 ревью всей работы): в консоль
                    // (`sink`), потому что там и стоит ведущий живого прогона, и в журнал (`journal::say`), потому что книга
                    // разговоров одна на окно и на бек — а уборка уже писала туда «заявка отменилась» про то, о чём никогда не
                    // сообщали. Слова — у зачисления (`enroll::request_came`), те же самые, что печатает окно.
                    peer_out::Out::Enroll(p) => {
                        let name = p.request.card_name().map(str::to_string);
                        let queued = requests.take(p);
                        let e = Event::Say(enroll::request_came(name.as_deref(), queued));
                        journal::say(&kit, &e);
                        sink(e);
                    }
                    peer_out::Out::Flow(..) => {}
                }
            }
        })
    });
    // Замыкание, а не ручка узла: слушатель собирается и без окна, и знать про поток узла ему незачем (см. `listen::Toward`).
    let to_channel: session::ToChannel = {
        let (node, card) = (node.clone(), ctx.cfg.current().id().clone());
        Arc::new(move |kind, stream| node.calls(&card, kind, stream))
    };
    // Список заявок — ТОТ ЖЕ, что отдан управляющему каналу: заявка местного агентского клиента встаёт в него рядом с заявками канала, и
    // набранный `1c-connect allow` отвечает обоим одним списком (спека локального доступа, 2.5).
    Ok((node, session::Wiring { serving, to_channel, ports: None, waiting }))
}

/// Туннель плюс мост, пока не нажмут Ctrl+C или сеанс не упадёт сам.
fn connect(ctx: &Ctx) -> Result<()> {
    cfg::require_file(&ctx.kit)?;
    // Один коннектор на УЧЁТНУЮ ЗАПИСЬ в пределах машины (задача 14: было —
    // на сеанс): вторая копия не борется за порты и замок проекта с этой —
    // см. `single_instance`. Просить первую копию показать окно НЕ просим:
    // человек запросил обслуживание в терминале, и чужое всплывшее окно с
    // нулевым кодом было бы ответом не на его вопрос (`acquire`).
    //
    // Замок — это открытый управляющий канал, и держится он до конца
    // функции. Первый снимок кладём сразу, не дожидаясь первой перемены в
    // сеансе: `connect` ОБСЛУЖИВАЕТ, и умолчание канала («выключен») было бы
    // о нём неправдой. Про связь он с круга правок 1 задачи 9 рассказывает
    // тем же снимком, что `serve` (`status_view`): состояние у него есть —
    // он держит и канал, и узел, — и молчать там, где слово возможно, эта
    // ветка себе запретила.
    let card = ctx.cfg.current().name.clone();
    let control = single_instance::acquire(&ctx.kit, false)?;
    // Межпроцессная часть замка проекта (`project::hold`): без этого вызова
    // файл не заводится, и второй долгоживущий процесс (другой редактор,
    // будущая подкоманда `mcp`) замка вовсе не увидит.
    project::set_lock_target(ctx.kit.state());
    // Холодный замок готовности — тот же вердикт, те же слова и то же место
    // по порядку, что у `serve` и у `gui::launch`: после замков, до того как
    // поднято хоть что-нибудь. Прежде `connect` его не спрашивал вовсе и
    // объявлял `serving: true` безусловно — а с задачи 9 это стало видно
    // наружу: канал говорил «обслуживаю», мост открывался, и агент получал
    // отказ без причины (Minor 7 ревью всей работы). Довода, по которому
    // `connect` был бы исключением, нет: обслуживает он ровно то же и ровно
    // тем же.
    if let Some(why) = gate::gate_now(&ctx.kit, &ctx.cfg) {
        return Err(gate::refuse_to_serve(&why));
    }
    control.show(status_view(&card, &session::State::Off));
    // `connect` — такой же владелец сеанса, как окно (спека, «у сеанса один
    // владелец»), и признак разрешения на диске обязан сказать «on» здесь
    // же, иначе подкоманда `mcp` отказывала бы в каждом вызове при исправно
    // работающей связи.
    let _ = allow::write(&ctx.kit, true);
    let _off = OffOnExit(&ctx.kit);
    let ports = ctx.cfg.ports();
    println!("База «{}»; порт {} (доступ к 1С). Ctrl+C — отключиться.", ctx.cfg.current().name, ports.mcp);
    // Узел держится до конца функции, а не до конца проводки — см. докстроку `peer_wiring`.
    let requests = enroll::Requests::default();
    let (_node, wiring) = peer_wiring(ctx, &requests)?;
    // Канал `connect` не только рассказывает, но и ДЕЛАЕТ — тем же исполнителем, что у `serve` и у окна (`control::serves`): клиенты у
    // канала одни, и держит его `connect` с задачи 14 наравне с ними. Без этой строки набранные `code`, `dial` и `requests` читали бы
    // «узел ещё не поднялся» при живом и работающем узле — то есть канал был бы открыт и пуст.
    control.answers(control::serves(ctx.kit.clone(), _node.clone(), one_c_connect::codes::Codes::default(), requests));
    // Перемена в сеансе — в канал, тем же снимком и по тому же доводу, что у `serve`: иначе `status` с другой машины читал бы
    // первый снимок вечно, то есть «связи нет» при живой связи.
    let on_state = {
        let (control, card) = (control.clone(), card.clone());
        move |st: session::State| control.show(status_view(&card, &st))
    };
    let mut s =
        session::start_with_enabled(ctx.cfg.clone(), ctx.kit.clone(), ctx.sink.clone(), Arc::new(AtomicBool::new(true)), wiring, on_state);
    let rt = tokio::runtime::Runtime::new()?;
    let r = rt.block_on(async {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => Ok(()),
            r = s.wait() => r,
        }
    });
    say_goodbye(&_node, &ctx.kit);
    let stopped = s.stop();
    r?;
    stopped?;
    println!("Отключено.");
    Ok(())
}

/// Прощание зачисленным сторонам — ПЕРВЫМ делом на выходе, до остановки сеанса, тем же порядком и тем же сроком, что у окна
/// (`gui::quit`).
///
/// Канал, закрытый молча, читается той стороной как обрыв, а обрыв она повторяет кругами и показывает «подключается снова» — вечно,
/// потому что звонить уже некуда. Слова превращают это в исход: круги прекращаются, и человек там читает «Та сторона закрыла
/// программу». До этой задачи командная строка узла не поднимала вовсе, и прощаться ей было нечем; теперь поднимает — значит и
/// прощаться обязана, иначе остановка стенда оставляла бы вторую сторону в кругах.
fn say_goodbye(node: &peer::Peer, kit: &Kit) {
    if !node.bye_all(one_c_connect::STOP_WAIT) {
        journal::write(kit, journal::Kind::Warn, "предупредить подключённых о выходе не удалось — у них связь просто оборвётся");
    }
}

/// Текст для журнала, если публикация не поднялась — `None`, если всё в
/// порядке. Отдельная чистая функция (не внутри `serve`) — чтобы решение
/// «что сказать при отказе» проверялось без настоящего httpd/apache и без
/// реального сеанса.
#[cfg(not(feature = "gui"))]
fn publication_failure_text(result: &Result<()>) -> Option<String> {
    result.as_ref().err().map(|e| format!("публикация базы не поднята: {e:#}"))
}

/// То же самое, что `connect`, но без вопросов и без печати плана: для
/// запуска без рабочего стола (стенд, автозапуск). Останавливается по
/// Ctrl+C, а на Linux — ещё и по SIGTERM, чтобы `docker stop` и остановка
/// стенда закрывали мосты штатно и срабатывала уборка группы процессов.
///
/// Путь сборки БЕЗ окна, и только её (задача 4 плана «Сопряжение переезжает
/// в бек»): значка там нет и быть не может — его код в сборку не входит, —
/// и спека разрешает это единственным случаем «машина без рабочего стола».
/// В сборке с окном `Cmd::Serve` идёт в `gui::launch(kit, Start::Serve)`, то
/// есть тем же путём, что двойной щелчок, со значком и без окна; второго
/// подъёма связи там нет вовсе, эта функция в неё не компилируется.
///
/// **Два решения у путей одинаковые — не перепутайте их с различиями.**
/// Обслуживание включает сам факт набранной команды: галочку «подключаться
/// при запуске» не спрашивает ни этот путь, ни `launch` в ветви
/// `Start::Serve` — она предпочтение ОКНА о том, что окно делает при старте
/// (круг правок 2). Холодный замок готовности спрашивают ОБА и оба
/// отказывают его словами, одними и теми же (`gate::refuse_to_serve`, зов
/// ниже в теле — круг правок 3). Снять здесь ту проверку как «дубль пути с
/// окном» нельзя: сюда путь с окном не компилируется вовсе.
///
/// Остаётся разница от сборки, а не от решения: значка нет (его код не
/// входит), журнал не усекается и ловушки паник нет (это делает `launch`), а
/// события идут на экран видом командной строки (`ctx.sink` — `[ ok ]`), а
/// не видом журнала.
#[cfg(not(feature = "gui"))]
fn serve(ctx: &Ctx) -> Result<()> {
    cfg::require_file(&ctx.kit)?;
    // Тот же единственный владелец на учётную запись, что у `connect` — см.
    // `single_instance`; и так же не просим первую копию показать окно:
    // `serve` поднимают планировщик и служба, которым нулевой код значил бы
    // «обслуживание идёт», а оно шло бы не здесь.
    //
    // Замок — это и есть управляющий канал (задача 14), и берётся он здесь,
    // раньше всего прочего: набранная команда обязана застать её открытой с
    // первого мига, а не с того, как поднялось обслуживание (публикация одна
    // умеет ждать порт секундами). Отдельного `open` ниже больше нет —
    // второй подъём канала не дался бы и самому себе.
    let control = single_instance::acquire(&ctx.kit, false)?;
    // Та же проводка замка проекта, что у `connect` — см. комментарий там.
    project::set_lock_target(ctx.kit.state());
    // Холодный замок готовности — тот же вердикт и в том же месте по порядку,
    // что на пути с окном (`gui::launch`): после замков, до того как поднято
    // хоть что-нибудь. Один вердикт на всех потребителей — ровно затем
    // `gate` и не за фичей `gui` (см. его заголовок). Заперт — значит агенту
    // всё равно ничего не достанется (нет платформы, базы, mcp-1c или вышел
    // срок), и стартовать, заняв порты и замок, значило бы обещать работу,
    // которой не будет, не сказав ни слова. Слова и код возврата — общие
    // (`gate::refuse_to_serve`).
    if let Some(why) = gate::gate_now(&ctx.kit, &ctx.cfg) {
        return Err(gate::refuse_to_serve(&why));
    }
    // На стенде связь держит именно `serve` (сам он и есть «окно» этого
    // рабочего места) — тот же признак разрешения, что пишет `connect`, см.
    // комментарий там.
    let _ = allow::write(&ctx.kit, true);
    let _off = OffOnExit(&ctx.kit);
    // Первый снимок — сразу, не дожидаясь первой же перемены в сеансе: до неё канал отвечал бы умолчанием, то есть «не обслуживает» при поднятом обслуживании.
    let card = ctx.cfg.current().name.clone();
    control.show(status_view(&card, &session::State::Off));
    // Без сеанса на стенде никто больше базу не публикует (см. спеку
    // «HTTP-сервис базы ведёт коннектор») — поднимаем её перед тем, как
    // начать слушать, тем же сервисом, что умрёт вместе с этим процессом
    // (ops_host::ensure_publication, Lifetime::WithCaller).
    //
    // Отказ не останавливает serve: транспорт MCP (порты mcp-1c/vrunner) не
    // зависит от публикации вовсе — она нужна только агенту, который зовёт
    // HTTP-сервис базы отдельно. Оборвать здесь весь сеанс значило бы гасить
    // работающий транспорт из-за соседней проблемы (например, порт занят
    // чужим apache2), которую человек ещё не разрешил — и заставлять
    // перезапускать всё заново, когда освободит порт. Громко сообщаем
    // (Fail — это и строка в журнале, и то, что видно на экране) и идём
    // дальше: `1c-connect check` уже знает отдельный факт о публикации
    // (`host.publication`), там отказ и смотреть.
    if let Some(text) = publication_failure_text(&ops_host::ensure_publication(ctx)) {
        ctx.fail(text);
    }
    // Узел держится до конца функции, а не до конца проводки — см. докстроку `peer_wiring`.
    let requests = enroll::Requests::default();
    let (_node, wiring) = peer_wiring(ctx, &requests)?;
    // Канал учится ДЕЛАТЬ, а не только рассказывать: `code` и `dial` с этой машины идут к ЭТОМУ узлу (задача 6 плана). Решает за него
    // бек целиком (`control::serves`) — тот же самый, что ставит себе окно, потому что клиенты у канала одни.
    control.answers(control::serves(ctx.kit.clone(), _node.clone(), one_c_connect::codes::Codes::default(), requests));
    // Состояние сеанса здесь прежде никому не отдавали (`|_| {}`), и отдавать было некому: экрана у этой сборки нет. Теперь его спрашивают каналом, и снимок обновляется на каждую перемену — так `status` с другой машины видит связь, а не последнее, что успел напечатать терминал.
    let on_state = {
        let (control, card) = (control.clone(), card.clone());
        move |st: session::State| control.show(status_view(&card, &st))
    };
    let mut s =
        session::start_with_enabled(ctx.cfg.clone(), ctx.kit.clone(), ctx.sink.clone(), Arc::new(AtomicBool::new(true)), wiring, on_state);
    let rt = tokio::runtime::Runtime::new()?;
    let r = rt.block_on(async {
        // Условный атрибут внутри `select!` макрос не принимает, поэтому
        // ожидание SIGTERM — отдельное будущее: на Linux оно ждёт сигнал, на
        // Windows не завершается никогда и ветка просто не срабатывает.
        let term = async {
            #[cfg(unix)]
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut t) => {
                    t.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
            #[cfg(not(unix))]
            std::future::pending::<()>().await
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = term => Ok(()),
            r = s.wait() => r,
        }
    });
    say_goodbye(&_node, &ctx.kit);
    let stopped = s.stop();
    r?;
    stopped?;
    Ok(())
}

/// Что рассказывают о себе каналу долгоживущие подкоманды — `serve` и `connect`: обслуживание включено (иначе ни та ни другая не дошли бы сюда), а слово про связь — из `contract::contract_word` и ниоткуда больше.
///
/// **Одно место на обе, и не за фичей `gui`** (круг правок 1 задачи 9). Прежде здесь стоял `#[cfg(not(feature = "gui"))]` — от того, что зовущим был один `serve`, которого в сборке с окном нет. Но `connect` есть в ОБЕИХ сборках, а вопрос у него тот же самый, и гейт означал бы, что в сборке с окном набранный `connect` о связи молчит, а в сборке без окна рассказывает. Предмет, существующий только в одной сборке при одном вопросе у обеих, — ровно то, что эта ветка снимала десять задач подряд.
///
/// **Почему `Enroll::default()` здесь честен.** Потоков отдельных карточек эти подкоманды не видят вовсе (`peer_wiring` молчит про `Out::Flow`: показать их на экране им негде), а ждущие заявки, которые они с задачи 7 копят, в СНИМОК не входят по другой причине — снимок рассказывает про связь, а заявку спрашивают отдельным вопросом (`Ask::Requests`), и говорить о ней дважды, да ещё разными словами, значило бы завести вторую меру. Единственное, что эти двое про связь знают, — состояние транспорта, и оно сюда и приходит. Карточка без состояния контракта строки не получает: `contract_word` отдаёт `None`, и канал слова за неё не выдумывает.
fn status_view(card: &str, st: &session::State) -> control::StatusView {
    use one_c_connect::contract::{contract_of, contract_word, Enroll};
    let word = contract_of(Some(st), &Enroll::default()).and_then(contract_word);
    // `Some`, а не `None`: эта подкоманда о связи СООБЩАЕТ — пустой список здесь значит «связей нет», и это правда, а не незнание (разница названа типом, см. `control::StatusView::cards`).
    let cards = word.map(|w| vec![control::CardState { name: card.to_string(), word: w.to_string() }]).unwrap_or_default();
    control::StatusView { serving: true, cards: Some(cards), kit: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Оконная ветвь `run` отдаёт подъём целиком одному пути и своей работы не делает** — красный тест круга правок 1 задачи 8.
    ///
    /// Чем куплен. До него ветвь сама искала комплект и заводила каталог состояния, и `?` этих двух строк нёс отказ в `main`, а
    /// тот печатает в консоль, которой у запуска с окном нет: кривое `ONEC_CONNECT_KIT` или нехватка прав на каталог состояния
    /// давали человеку молчаливый выход с кодом 1 — то самое положение 15.11, только обойдённое с фланга. Теперь обе строки живут
    /// за `gui::launch_window`, под общим сторожем слов (`gui::seen_by_the_person`).
    ///
    /// Сторож ТЕКСТОВЫЙ, и это не от лени: обе строки отказывают до всякого окна, а показ сообщения ОС и выход из процесса в
    /// прогоне не воспроизводятся вовсе. Приём тот же, что у `verify::tests` с `pack.sh` и `Dockerfile.1c`, — читаем
    /// поставляемый исходник и смотрим, что в нём написано. Отсюда же правило для того, кто будет править ветвь: имён этих нет в
    /// ней и в комментариях, потому что сторож прозу от кода не отличает.
    #[cfg(feature = "gui")]
    #[test]
    fn the_window_branch_hands_the_whole_start_to_one_path() {
        const SRC: &str = include_str!("main.rs");
        let from = SRC.find("fn run()").expect("`run` на месте");
        let to = from + SRC[from..].find("let cli = Cli::parse();").expect("разбор командной строки на месте");
        let branch = &SRC[from..to];
        for name in ["Kit::discover", "ensure_state", "wire_state"] {
            assert!(!branch.contains(name), "{name} в оконной ветви: его отказ уйдёт мимо показа слов, и человек не увидит ничего");
        }
        assert!(branch.contains("gui::launch_window(hidden)"), "оконная ветвь обязана отдавать подъём единственному пути");
    }

    /// **Отказ ЧТЕНИЯ настроек у долгоживущих команд оставляет след на диске.**
    ///
    /// Чем опасен случай (ruling ведущего, второй круг ревью 6.3; замер до правки — ноль строк журнала). Подъём журналит свои
    /// отказы, но отказ чтения случается раньше всех них: `ctx` ещё нет. Для `serve` и `connect` человека у экрана может не быть
    /// вовсе — их поднимают задачей планировщика, — и такой отказ был виден только в консоли, которой никто не читает. Человек
    /// увидел бы лишь, что агенты до базы не достают.
    ///
    /// Сторож ТЕКСТОВЫЙ по тому же доводу, что у соседа выше: отказ чтения и выход из процесса в прогоне не воспроизводятся. Держит
    /// он три вещи — что след оставляется, что оставляется он ровно у этих двух команд и что СЛОВА отсюда не печатаются (печать одна
    /// на программу, рамкой `journal::stopped`; вторая была бы двойным произнесением).
    #[test]
    fn a_failed_read_leaves_a_trace_for_the_long_running_commands() {
        const SRC: &str = include_str!("main.rs");
        let from = SRC.find("let cfg = {").expect("чтение настроек на месте");
        let to = from + SRC[from..].find("let ctx = make_ctx").expect("сборка обихода на месте");
        let read = &SRC[from..to];
        let code: String = read.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");

        assert!(code.contains("record_stop"), "след на диске обязан остаться:\n{code}");
        for long_running in ["Cmd::Serve", "Cmd::Connect"] {
            assert!(code.contains(long_running), "{long_running} поднимают задачей планировщика — его отказу нужен журнал:\n{code}");
        }
        // Набранные руками команды в журнал не пишут: человек читает отказ там же, где набрал, а журнал — не свалка прочитанного.
        for typed in ["Cmd::Check", "Cmd::Verify", "Cmd::Status", "Cmd::Export"] {
            assert!(!code.contains(typed), "{typed} набирают руками — его отказ уже прочитан:\n{code}");
        }
        assert!(!code.contains("eprintln!"), "слова печатает одно место на программу, и это не здесь:\n{code}");
    }

    #[test]
    fn serve_is_a_subcommand() {
        let cli = Cli::try_parse_from(["1c-connect", "serve"]).expect("serve разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Serve)));
    }

    #[test]
    fn serve_takes_no_flags_of_its_own() {
        assert!(Cli::try_parse_from(["1c-connect", "serve", "--port", "1"]).is_err());
    }

    /// `use` разбирается и с именем, и без — без имени список, с именем
    /// переключение (`use_card`, логика сама — в `cfg::switch_current`
    /// и `cfg::cards_overview`, проверены там).
    #[test]
    fn use_takes_an_optional_card_name() {
        let cli = Cli::try_parse_from(["1c-connect", "use"]).expect("use без имени разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Use { name: None })));
        let cli = Cli::try_parse_from(["1c-connect", "use", "Ромашка"]).expect("use с именем разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Use { name: Some(n) }) if n == "Ромашка"));
    }

    /// `code` и `dial` разбираются и с именем карточки, и без: имя — необязательное, без него берётся текущая карточка. Код у `dial`,
    /// наоборот, обязателен — звонить без него некуда, и отказ здесь честнее пустой строки, уехавшей в узел.
    #[test]
    fn code_and_dial_take_an_optional_card_name() {
        let cli = Cli::try_parse_from(["1c-connect", "code"]).expect("code без имени разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Code { card: None })));
        let cli = Cli::try_parse_from(["1c-connect", "code", "Ромашка"]).expect("code с именем разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Code { card: Some(n) }) if n == "Ромашка"));
        let cli = Cli::try_parse_from(["1c-connect", "dial", "кодик"]).expect("dial с одним кодом разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Dial { code, card: None }) if code == "кодик"));
        let cli = Cli::try_parse_from(["1c-connect", "dial", "кодик", "Ромашка"]).expect("dial с кодом и именем разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Dial { code, card: Some(n) }) if code == "кодик" && n == "Ромашка"));
        // Обмен папкой: без имени — текущая карточка, с именем — названная.
        let cli = Cli::try_parse_from(["1c-connect", "sync"]).expect("sync без имени разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Sync { card: None })));
        let cli = Cli::try_parse_from(["1c-connect", "sync", "Ромашка"]).expect("и с именем");
        assert!(matches!(cli.cmd, Some(Cmd::Sync { card: Some(n) }) if n == "Ромашка"));
        assert!(Cli::try_parse_from(["1c-connect", "dial"]).is_err(), "без кода звонить некуда — отказ, а не пустая строка в узел");
    }

    /// `requests` аргументов не берёт вовсе, а `allow`/`decline` требуют отпечаток: ответить «всем сразу» здесь нечем, и это не
    /// придирка разбора — автоматического разрешения в продукте нет (закон 6 спеки), каждый ответ называет свою заявку.
    ///
    /// Имя карточки — второе слово и необязательное: ключ заявки это пара (отпечаток, карточка), но вторая половина нужна только
    /// там, где одна сторона просит разрешения сразу по нескольким.
    #[test]
    fn requests_takes_nothing_and_an_answer_always_names_its_request() {
        let cli = Cli::try_parse_from(["1c-connect", "requests"]).expect("requests разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Requests)));
        let cli = Cli::try_parse_from(["1c-connect", "allow", "…8d61"]).expect("allow с отпечатком разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Allow { fingerprint, card: None }) if fingerprint == "…8d61"));
        let cli = Cli::try_parse_from(["1c-connect", "allow", "…8d61", "Ромашка"]).expect("allow с отпечатком и карточкой разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Allow { card: Some(c), .. }) if c == "Ромашка"));
        let cli = Cli::try_parse_from(["1c-connect", "decline", "…8d61"]).expect("decline с отпечатком разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Decline { fingerprint, card: None }) if fingerprint == "…8d61"));
        let cli = Cli::try_parse_from(["1c-connect", "decline", "…8d61", "Ромашка"]).expect("decline с отпечатком и карточкой");
        assert!(matches!(cli.cmd, Some(Cmd::Decline { card: Some(c), .. }) if c == "Ромашка"));
        assert!(Cli::try_parse_from(["1c-connect", "allow"]).is_err(), "без отпечатка разрешать нечего — отказ, а не «все сразу»");
        assert!(Cli::try_parse_from(["1c-connect", "decline"]).is_err(), "и отклонять тоже");
    }

    /// «Пустить агента» есть и в командной строке — красный тест задачи 6 работы 7.12 (закон 3 спеки интерфейса: командная
    /// строка умеет всё, что окно, и подкоманда у действия подвала своя).
    #[test]
    fn the_guest_subcommand_parses() {
        assert!(Cli::try_parse_from(["1c-connect", "guest"]).is_ok(), "«пустить агента» есть и в командной строке");
    }

    /// `peers` имя карточки не требует (без него — все карточки: человек приходит посмотреть, кому он что дал, а не кому дал по
    /// текущей карточке). `revoke` партнёра требует ОБЕ половины адреса — отпечаток первым, тем же порядком, что у `allow`: строка,
    /// которую человек копирует из списка, у обеих команд читается одинаково. А вот БЕЗ имени карточки `revoke` больше не ошибка:
    /// у агентского клиента (`guests::Guests`) карточки не бывает вовсе, и отпечаток один — его адрес целиком (задача 6).
    #[test]
    fn peers_takes_an_optional_card_and_revoke_takes_a_card_for_a_peer_or_none_for_an_agent() {
        let cli = Cli::try_parse_from(["1c-connect", "peers"]).expect("peers без имени разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Peers { card: None })));
        let cli = Cli::try_parse_from(["1c-connect", "peers", "Ромашка"]).expect("peers с именем разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Peers { card: Some(c) }) if c == "Ромашка"));
        let cli = Cli::try_parse_from(["1c-connect", "revoke", "…8d61", "Ромашка"]).expect("revoke с обеими половинами разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Revoke { fingerprint, card: Some(c) }) if fingerprint == "…8d61" && c == "Ромашка"));
        // Без второго слова — отзыв АГЕНТА: карточки у него нет вовсе, и это не «любая из карточек партнёра» (такого выбора
        // команда не делает никогда), а чёткий третий случай.
        let cli = Cli::try_parse_from(["1c-connect", "revoke", "…8d61"]).expect("revoke без карточки разбирается — это отзыв агента");
        assert!(matches!(cli.cmd, Some(Cmd::Revoke { fingerprint, card: None }) if fingerprint == "…8d61"));
        assert!(Cli::try_parse_from(["1c-connect", "revoke"]).is_err(), "без отпечатка отзывать нечего ни партнёру, ни агенту");
    }

    /// Ровно два сервера — те самые имена, что увидит `settings.json` Zed и
    /// `~/.pi/agent/mcp.json` (спека «MCP в редакторе», «Не цели»). Третьему
    /// имени взяться неоткуда: `McpServer` — закрытый `ValueEnum`.
    #[test]
    fn mcp_takes_exactly_our_two_server_names() {
        let cli = Cli::try_parse_from(["1c-connect", "mcp", "1c"]).expect("1c разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Mcp { server: McpServer::OneC })));
        let cli = Cli::try_parse_from(["1c-connect", "mcp", "vrunner"]).expect("vrunner разбирается");
        assert!(matches!(cli.cmd, Some(Cmd::Mcp { server: McpServer::Vrunner })));
        assert!(Cli::try_parse_from(["1c-connect", "mcp", "bsl-reference"]).is_err(), "чужой сервер не проходит мимо clap");
        assert!(Cli::try_parse_from(["1c-connect", "mcp"]).is_err(), "без имени сервера — отказ");
    }

    /// Два скрытых способа запуска окна — двойной щелчок и автозапуск при входе в систему — разбираются до `Cli::parse()` и
    /// отличаются только значением `hidden`. Подкоманды сюда не попадают: `serve` разбирает clap, и его `Start` собирается в `run`.
    #[cfg(feature = "gui")]
    #[test]
    fn a_double_click_and_the_autostart_differ_only_in_whether_the_window_shows() {
        assert_eq!(hidden_for_args(&["1c-connect".into()]), Some(false), "двойной щелчок — с окном");
        assert_eq!(hidden_for_args(&["1c-connect".into(), "--tray".into()]), Some(true), "автозапуск при входе — без окна");
        assert_eq!(hidden_for_args(&["1c-connect".into(), "serve".into()]), None, "подкоманду разбирает clap, а не этот разбор");
    }

    #[cfg(not(feature = "gui"))]
    #[test]
    fn a_failed_publication_is_reported_but_serve_keeps_going() {
        // Решение из отчёта: занятый порт публикации не должен обрывать
        // сеанс MCP — только громко сообщить. Здесь проверяем именно текст
        // и факт «есть сообщение», не настоящий serve (тот поднимает
        // реальные сокеты и ждёт Ctrl+C).
        let err: Result<()> = Err(anyhow::anyhow!("HTTP-сервис базы не поднят: порт 127.0.0.1:8083 уже занят"));
        let text = publication_failure_text(&err).expect("отказ должен дать сообщение");
        assert!(text.contains("публикация"), "{text}");
        assert!(text.contains("8083"), "{text}");
    }

    #[cfg(not(feature = "gui"))]
    #[test]
    fn a_successful_publication_has_nothing_to_report() {
        let ok: Result<()> = Ok(());
        assert!(publication_failure_text(&ok).is_none());
    }

    /// Снимок за каналом долгоживущих подкоманд говорит словами ОБЩЕГО словаря (`contract_word`), а не своими: ровно за этим словарь и переезжал в бек. Проверяются оба исхода — состояние, у которого слово есть, и состояние, у которого его нет.
    ///
    /// Без `#[cfg]` с круга правок 1 задачи 9: снимок складывают двое (`serve` и `connect`), и второй живёт в ОБЕИХ сборках. Гейт здесь означал бы, что в сборке с окном эту меру не гоняет никто.
    #[test]
    fn serve_and_connect_name_the_link_with_the_shared_dictionary() {
        let up = status_view("Ромашка", &session::State::Up { since: std::time::Instant::now() });
        assert!(up.serving, "набранные serve и connect обслуживают — иначе они бы не стартовали");
        let cards = up.cards.expect("обе подкоманды о связи СООБЩАЮТ, а не молчат");
        assert_eq!(cards.len(), 1, "у карточки есть что сказать о связи");
        assert_eq!(cards[0].name, "Ромашка");
        assert_eq!(cards[0].word, one_c_connect::contract::contract_word(one_c_connect::contract::Contract::Up).unwrap());
        let off = status_view("Ромашка", &session::State::Off);
        assert!(off.serving, "обслуживание включено и до первого подключения");
        assert_eq!(off.cards, Some(vec![]), "связей нет — и это сказано, а не умолчано: `Some` пустой, не `None`");
    }
}
