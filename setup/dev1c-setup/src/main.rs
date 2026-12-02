//! Установка среды разработки 1С — командами. У любой есть `--dry-run`:
//! печатает план и ничего не делает.
//!
//! Окна у этой программы нет. Оно жило здесь за флагом `gui`, выключенным по
//! умолчанию, и в поставку не уходило ни разу: оконная сборка на Windows
//! помечается `windows_subsystem = "windows"`, а такую программу PowerShell не
//! ждёт. Снято 12.11 — отложенный код не стареет только в git.

mod barrier;
mod cfg;
mod llama;
mod ops;
mod ops_llama;
mod ui;
mod verify;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use common::kit::Kit;
use common::op::CleanLevel;
use common::{AlwaysDefault, Event, Prompt, Runner, StdinPrompt};
use ops::Ctx;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "dev1c-setup",
    version = env!("CARGO_PKG_VERSION"),
    about = "Установка среды разработки 1С",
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
    /// Каталог комплекта (по умолчанию — рядом с программой, или DEV1C_KIT).
    #[arg(long, global = true)]
    kit: Option<String>,
    /// Не задавать вопросов: значения по умолчанию.
    #[arg(short = 'y', long, global = true)]
    yes: bool,
    /// Только командные строки плана, по одной (с --dry-run): из них собрана
    /// страница «Ручной путь» в инструкции администратора.
    ///
    /// `requires = "dry_run"` — не удобство, а защита: ключ глушит приёмник
    /// событий, и без --dry-run `--commands clean --data` снял бы тома молча,
    /// не напечатав и не записав в журнал ни строки.
    #[arg(long, global = true, requires = "dry_run")]
    commands: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Применить всё, чего не хватает, и проверить.
    Install {
        /// Только одна операция, по идентификатору (image, container…).
        #[arg(long)]
        only: Option<String>,
    },
    /// Состояние операций, без изменений на машине.
    Status,
    /// Изменить параметр (port=4000, memory=16g, gpu=false) и применить только разошедшееся.
    Change { values: Vec<String> },
    /// Проверки по фактам; код возврата 1 при провале. Отчёт — last-check.txt.
    Check,
    /// Снять контейнер (--stack) или и данные тоже (--data).
    Clean {
        #[arg(long)]
        stack: bool,
        #[arg(long)]
        data: bool,
    },
    /// Сверить комплект с контрольными суммами.
    Verify,
    /// Собрать список контрольных сумм (при сборке поставки).
    Checksums,
    /// Напечатать образец dev1c.toml.
    Example {
        /// Форма обслуживания модели для образца: host, docker или remote.
        #[arg(long)]
        serve: Option<String>,
        /// Файл модели в образце: для docker — путь относительно комплекта
        /// (model/GLM-4.7-Flash-UD-Q4_K_XL.gguf), для host — полный путь. Без
        /// ключа параметр остаётся пустым.
        #[arg(long, requires = "serve")]
        model: Option<String>,
    },
}

fn main() {
    common::console::attach();
    let code = match run() {
        Ok(true) => 0,
        // Проверка не прошла — об этом уже сказано своими словами, и код
        // возврата остаётся ненулевым. «Остановлено» здесь было бы неправдой:
        // установка прошла целиком, среда поднята, не сошлись факты.
        Ok(false) => 1,
        Err(e) => {
            eprintln!();
            eprintln!("Остановлено: {e:#}");
            1
        }
    };
    common::console::hold_window();
    std::process::exit(code);
}

/// «1 проверка не прошла», «2 проверки не прошли», «5 проверок не прошли».
/// Глагол меняется вместе с числом, иначе итоговая строка — та самая
/// небрежность, по которой судят обо всей программе.
fn failed_checks_phrase(n: usize) -> String {
    let verb = if n % 10 == 1 && n % 100 != 11 { "прошла" } else { "прошли" };
    format!("{} не {verb}", common::word::count(n as u64, "проверка", "проверки", "проверок"))
}

/// Как отвечать на вопросы без терминала: безобидная работа идёт по
/// умолчанию, удаление данных без возможности спросить — отказ, а с
/// терминалом — спрашиваем как обычно.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Default,
    Refuse,
    Ask,
}

/// SSH-сессия без терминала (`ssh host dev1c-setup install`, служба systemd,
/// шаг CI) не должна зависать на вопросе — вопрос с stdin, который никто не
/// ответит, виснет навсегда. Безобидная работа (install, снять контейнер)
/// идёт по умолчанию; удаление данных клиента без терминала — не делается
/// молча, только явным ключом --yes.
fn answers_without_tty(has_tty: bool, cmd: &Cmd) -> Answer {
    if has_tty {
        return Answer::Ask;
    }
    let destructive = matches!(cmd, Cmd::Clean { data: true, .. });
    if destructive {
        Answer::Refuse
    } else {
        Answer::Default
    }
}

/// Отказ без терминала — только для настоящего изменения на машине:
/// `--dry-run` печатает план и ничего не делает, отказывать ему незачем;
/// `--yes` — явное разрешение, второй отказ после него не нужен.
fn refuses_without_tty(answer: Answer, yes: bool, dry_run: bool) -> bool {
    !dry_run && answer == Answer::Refuse && !yes
}

/// Вопрос «наберите имя контейнера» защищает от случайного удаления в
/// интерактивной сессии; `--yes` — это и есть осознанное разрешение, так что
/// вопрос не переспрашивается, а просто не задаётся (не отвечается именем
/// автоматически — это пустило бы и случайный Enter).
fn needs_typed_name_confirmation(data: bool, yes: bool) -> bool {
    data && !yes
}

/// `--commands` обещает печать вместо работы, и обещание должно держаться у
/// любой команды, а не только у той, которая его умеет. Ключ глобальный
/// (иначе `install --dry-run --commands` не разобрать), поэтому он
/// запрещается там, где печатать нечего: `clean --commands` не печатал бы
/// команды, зато молча прошёл бы по томам.
fn commands_fits(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::Install { .. })
}

/// Строка для `--commands`: команда печатается как есть, чтобы её можно было
/// скопировать в терминал. Всё остальное — наши пояснения, в этом режиме их
/// печатает не приёмник событий, а обход операций.
fn command_line(e: &Event) -> Option<String> {
    match e {
        Event::Command(c) => Some(c.clone()),
        _ => None,
    }
}

fn make_ctx(kit: Kit, dry_run: bool, yes: bool, commands: bool) -> Result<Ctx> {
    let cfg = cfg::Cfg::load(&kit)?;
    let k = kit.clone();
    let sink = Arc::new(move |e: Event| {
        // Печать плана командами: ни значков, ни журнала — вывод уходит в
        // страницу, а комплект при сборке не должен обрастать нашим следом.
        if commands {
            if let Some(l) = command_line(&e) {
                println!("{l}");
            }
            return;
        }
        if k.journal(&e) {
            return;
        }
        match e {
            Event::Ok(t) => println!("  [ ok ] {t}"),
            Event::Warn(t) => println!("  [ !! ] {t}"),
            Event::Fail(t) => println!("  [FAIL] {t}"),
            Event::Say(t) => println!("{t}"),
            Event::Progress(p) => println!("{}", p.phase.title()),
            Event::Command(_) | Event::Output { .. } => {}
        }
    });
    let prompt: Box<dyn Prompt> = if yes { Box::new(AlwaysDefault) } else { Box::new(StdinPrompt) };
    Ok(Ctx { kit, cfg, dry_run, sink, prompt })
}

fn run() -> Result<bool> {
    let cli = Cli::parse();
    let kit = match &cli.kit {
        Some(p) => Kit::at(p),
        None => Kit::discover("DEV1C_KIT")?,
    };
    if let Some(Cmd::Example { serve, model }) = &cli.cmd {
        match serve {
            Some(s) => {
                anyhow::ensure!(matches!(s.as_str(), "host" | "docker" | "remote"), "--serve: host, docker или remote");
                print!("{}", cfg::Cfg::example_for(s, model.as_deref())?);
            }
            None => print!("{}", cfg::EXAMPLE),
        }
        return Ok(true);
    }
    // Нет терминала на stdin — вопрос о подтверждении завис бы навсегда.
    let has_tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
    let cmd = cli.cmd.unwrap_or(Cmd::Status);
    anyhow::ensure!(
        !cli.commands || commands_fits(&cmd),
        "--commands печатает установку командами: он только при `install --dry-run --commands`"
    );
    let answer = answers_without_tty(has_tty, &cmd);
    if refuses_without_tty(answer, cli.yes, cli.dry_run) {
        anyhow::bail!(
            "нет терминала для подтверждения, удаление данных без него не делается — повторите команду с --yes, если это точно нужно"
        );
    }
    let yes = if answer == Answer::Default { true } else { cli.yes };
    let mut ctx = make_ctx(kit, cli.dry_run, yes, cli.commands)?;
    let ops = ops::server(&ctx.cfg);
    match cmd {
        Cmd::Example { .. } => unreachable!(),
        Cmd::Status => {
            println!("Комплект: {}", ctx.kit.root.display());
            println!();
            for (id, title, st) in common::run::status(&ctx, &ops) {
                println!("  {:<10} {:<20} {}", id, title, st.label());
            }
            println!();
            println!("Применить то, чего не хватает: dev1c-setup install");
        }
        Cmd::Install { only } if cli.commands => {
            anyhow::ensure!(only.is_none(), "--commands печатает весь путь целиком, без --only");
            print_commands(&ctx, &ops)?;
        }
        Cmd::Install { only } => {
            // Сверка комплекта до первого шага: ставить из битого архива —
            // значит разбирать потом ошибку движка контейнеров.
            if only.is_none() && !ctx.dry_run {
                ops::kit_is_intact(&ctx)?;
            }
            common::run::apply_all(&ctx, &ops, only.as_deref(), false)?;
            if ctx.dry_run || only.is_some() {
                return Ok(true);
            }
            println!();
            let failed = check(&ctx)?;
            let [rdp, gitea, _model, ssh] = ctx.cfg.ports();
            println!();
            // Адрес этой машины известен — печатаем его, а не «<адрес>»:
            // администратор диктует его разработчикам как есть.
            let addresses = ui::local_addresses();
            let host = addresses.first().cloned().unwrap_or_else(|| ui::ADDRESS_UNKNOWN.to_string());
            println!("Среда запущена:");
            println!("  Рабочие места   mstsc /v:{host}:{rdp}  —  dev1/dev1, dev2/dev2, dev3/dev3");
            println!("  Репозитории     http://{host}:{gitea}");
            println!("  Сервер модели   {} ({})", ctx.cfg.model_url(), ctx.cfg.model_alias());
            println!("  Для 1c-connect  {host}:{ssh}");
            if addresses.len() > 1 {
                println!("  Другие адреса   {}", addresses[1..].join(", "));
            }
            // Адреса печатаются и при провале проверки: контейнер работает,
            // и администратору нужно, что диктовать разработчикам. Раньше
            // `check(&ctx)?` уходил с ошибкой до этих строк, и поднятая среда
            // выглядела несостоявшейся — ни адресов, ни паролей, одно
            // «Остановлено».
            if failed > 0 {
                println!();
                println!("{} — разберите строки FAIL выше, отчёт лежит рядом.", failed_checks_phrase(failed));
                return Ok(false);
            }
        }
        Cmd::Change { values } => {
            apply_changes(&mut ctx, &values)?;
            let ops = ops::server(&ctx.cfg);
            let touched = common::run::apply_all(&ctx, &ops, None, true)?;
            // `change` правит параметры и применяет только расхождения —
            // ставить то, чего нет, он не должен. Значит на ещё не
            // установленной машине применять нечего, и об этом надо сказать:
            // иначе человек решит, что команда сработала целиком.
            if touched == 0 {
                ctx.say(
                    "применять было нечего: параметр записан в dev1c.toml. Если стенд ещё не установлен — dev1c-setup install".to_string(),
                );
            }
            // Служба пересоздана — числа окна могли измениться: замер заново,
            // иначе контейнер и Zed остаются с прежними.
            if touched > 0 && ctx.cfg.form() != cfg::Form::Remote && !ctx.dry_run {
                common::run::apply_all(&ctx, &ops, Some("llama.answers"), false)?;
                common::run::apply_all(&ctx, &ops, None, true)?;
            }
        }
        Cmd::Check => {
            let failed = check(&ctx)?;
            if failed > 0 {
                println!();
                println!("{} — разберите строки FAIL выше, отчёт лежит рядом.", failed_checks_phrase(failed));
                return Ok(false);
            }
        }
        Cmd::Clean { stack, data } => {
            anyhow::ensure!(stack || data, "укажите уровень: --stack (снять контейнер) или --data (и удалить данные)");
            let level = if data { CleanLevel::Data } else { CleanLevel::Stack };
            for (id, title, acts) in common::run::clean_plan(&ctx, &ops, level) {
                println!("== {id} — {title}");
                for a in acts {
                    println!("   · {a}");
                }
            }
            println!();
            println!("{}", ui::clean_note(level));
            if ctx.dry_run {
                println!();
                println!("План напечатан, на машине ничего не менялось.");
                return Ok(true);
            }
            if needs_typed_name_confirmation(data, cli.yes) {
                println!();
                let name = ctx.prompt.ask("Введите имя стенда (name в dev1c.toml), чтобы подтвердить удаление", "");
                anyhow::ensure!(name == ctx.cfg.server.name, "имя не совпало, ничего не удалено");
            }
            common::run::clean_apply(&ctx, &ops, level)?;
            println!();
            println!("{}", ui::clean_done(level));
        }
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
            println!("В checksums.txt записано {}.", common::word::count(n as u64, "сумма", "суммы", "сумм"));
        }
    }
    Ok(true)
}

/// Пары «ключ значение» из слов командной строки. Принимается и знак
/// равенства, и пробел: `port=4000` и `port 4000` — одно и то же. Через пробел
/// человек пишет чаще, а отказ «ожидалось ключ=значение» на такой строке был
/// бы придиркой к форме там, где сказано всё.
fn pairs(values: &[String]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut it = values.iter();
    while let Some(v) = it.next() {
        match v.split_once('=') {
            Some((k, val)) => out.push((k.to_string(), val.to_string())),
            None => {
                let val = it.next().with_context(|| format!("у параметра {v} нет значения; пишите {v}=<значение> или {v} <значение>"))?;
                out.push((v.clone(), val.clone()));
            }
        }
    }
    Ok(out)
}

/// `port=4000 memory=16g gpu=false` → в toml комплекта. Правится файл, не
/// память: следующий запуск должен видеть новые значения как желаемые.
///
/// Таблица ключей НАРОЧНО неполная: `[server] name` сюда не входит и не
/// входил — имя контейнера и приставку его томов менять у живой установки
/// нечему, старые контейнер и тома осиротели бы молча. Всё остальное из
/// `dev1c.example.toml` здесь есть; заводя новый ключ, допишите и сюда, и в
/// перечисление в отказе ниже.
fn apply_changes(ctx: &mut Ctx, values: &[String]) -> Result<()> {
    anyhow::ensure!(!values.is_empty(), "что менять? Например: dev1c-setup change port=4000");
    for (k, val) in pairs(values)? {
        let (k, val) = (k.as_str(), val.as_str());
        match k {
            "port" => ctx.cfg.server.port = val.parse().context("port — число")?,
            "memory" => ctx.cfg.server.memory = val.into(),
            "gpu" => ctx.cfg.server.gpu = matches!(val, "true" | "да" | "1"),
            "engine" => ctx.cfg.server.engine = val.into(),
            // Без приставки тоже: `[model]` единственный, у кого есть адрес
            // публикации, и `change expose 0.0.0.0` — то, что человек напишет.
            "expose" | "model.expose" => ctx.cfg.model.expose = val.into(),
            "model.serve" => ctx.cfg.model.serve = val.into(),
            "model.url" => ctx.cfg.model.url = val.into(),
            "model.key" => ctx.cfg.model.key = val.into(),
            "model.name" => ctx.cfg.model.name = val.into(),
            "model.file" => ctx.cfg.model.file = val.into(),
            "model.port" => ctx.cfg.model.port = val.parse().context("model.port — число")?,
            "model.memory" => ctx.cfg.model.memory = val.into(),
            "model.agents" => ctx.cfg.model.agents = val.parse().context("model.agents — число")?,
            "model.slots" => ctx.cfg.model.slots = val.parse().context("model.slots — число")?,
            "model.fit_ctx" => ctx.cfg.model.fit_ctx = val.parse().context("model.fit_ctx — число")?,
            other => anyhow::bail!(
                "неизвестный параметр {other}; есть: port, memory, gpu, engine, expose, model.serve, model.file, model.url, model.key, model.name, model.port, model.memory, model.agents, model.slots, model.fit_ctx"
            ),
        }
    }
    ctx.cfg.validate()?;
    if !ctx.dry_run {
        common::kit::write_text(&ctx.kit.path(cfg::FILE), &cfg::Cfg::render(&ctx.cfg))?;
        ctx.ok(format!("{} обновлён", cfg::FILE));
    }
    Ok(())
}

#[cfg(test)]
mod tty_tests {
    use super::*;

    #[test]
    fn an_ssh_session_without_a_terminal_does_not_hang_on_questions() {
        assert_eq!(answers_without_tty(false, &Cmd::Install { only: None }), Answer::Default);
        // Удаление данных без терминала не делается молча: только явным ключом.
        assert_eq!(answers_without_tty(false, &Cmd::Clean { stack: false, data: true }), Answer::Refuse);
        assert_eq!(answers_without_tty(true, &Cmd::Clean { stack: false, data: true }), Answer::Ask);
        // Снять контейнер без терминала можно: данные остаются на месте.
        assert_eq!(answers_without_tty(false, &Cmd::Clean { stack: true, data: false }), Answer::Default);
    }

    #[test]
    fn a_dry_run_is_never_refused_for_lack_of_a_terminal() {
        // Без --dry-run и без --yes — отказ, как раньше.
        assert!(refuses_without_tty(Answer::Refuse, false, false));
        // --dry-run ничего не меняет на машине: отказывать ему незачем.
        assert!(!refuses_without_tty(Answer::Refuse, false, true));
        // --yes — явное разрешение, второй отказ не нужен.
        assert!(!refuses_without_tty(Answer::Refuse, true, false));
        // Безобидная команда — отказа никогда не было.
        assert!(!refuses_without_tty(Answer::Default, false, false));
    }

    #[test]
    fn typed_name_confirmation_is_skipped_only_with_explicit_yes() {
        // --stack: не про данные, вопрос не про это.
        assert!(!needs_typed_name_confirmation(false, false));
        // --data без --yes: обычное интерактивное подтверждение именем.
        assert!(needs_typed_name_confirmation(true, false));
        // --data --yes: --yes — это и есть осознанное разрешение,
        // переспрашивать имя контейнера уже не нужно.
        assert!(!needs_typed_name_confirmation(true, true));
    }
}

/// Тот же путь установки, но командами: заголовок операции, её план словами
/// и строки, которые она выполнила бы. Движок контейнеров в режиме показа не
/// вызывается (`common::docker` печатает команду и возвращается), поэтому
/// обход идёт и там, где ни Docker, ни карты нет — на машине сборки комплекта.
///
/// Операции обходятся подряд, без опроса состояния: страница описывает
/// установку с нуля, а на машине сборки состояние взять негде.
/// Ошибка операции не прерывает обход — здесь ничего не ставится, а `env`
/// упирается в неотвечающий Docker на любой машине сборки. Но и молчать о ней
/// нельзя: оборвавшаяся операция — это потерянный шаг на странице, поэтому
/// она называется в stderr (страница собирается из stdout), а полноту пути по
/// операциям проверяет scripts/manual-path.sh.
fn print_commands(ctx: &Ctx, ops: &[Box<dyn common::op::Op<Ctx>>]) -> Result<()> {
    anyhow::ensure!(ctx.dry_run, "--commands только с --dry-run: иначе это была бы установка, а не её описание");
    anyhow::ensure!(
        ctx.cfg.form() == cfg::Form::Docker,
        "--commands собирает ручной путь для serve = \"docker\": у формы host установка регистрирует службу на самой машине, и такой путь командами не переписывается"
    );
    for op in ops {
        println!("== {} — {}", op.id(), op.title());
        for a in op.plan(ctx) {
            println!("· {}", a.0);
        }
        if let Err(e) = op.apply(ctx) {
            eprintln!("{}: операция оборвалась, её команд в пути может не быть: {e:#}", op.id());
        }
    }
    Ok(())
}

#[cfg(test)]
mod commands_tests {
    use super::*;

    #[test]
    fn dry_run_with_commands_prints_the_command_lines_and_nothing_else() {
        // Событие Command печатается как есть, без значка и без «$».
        assert_eq!(
            command_line(&Event::Command("docker volume create dev1c-home".into())),
            Some("docker volume create dev1c-home".to_string())
        );
        assert_eq!(command_line(&Event::Ok("готово".into())), None);
    }

    #[test]
    fn commands_is_not_accepted_where_it_would_do_instead_of_print() {
        // Без --dry-run ключ не принимается вовсе: иначе он заглушил бы
        // вывод настоящей работы.
        assert!(Cli::try_parse_from(["dev1c-setup", "--commands", "install"]).is_err());
        assert!(Cli::try_parse_from(["dev1c-setup", "--commands", "--dry-run", "install"]).is_ok());
        // И только у install: у остальных печатать нечего, а делать — есть что.
        assert!(commands_fits(&Cmd::Install { only: None }));
        assert!(!commands_fits(&Cmd::Clean { stack: false, data: true }));
        assert!(!commands_fits(&Cmd::Status));
        assert!(!commands_fits(&Cmd::Check));
    }
}

/// Сколько фактов не сошлось. Решение, что с этим делать, принимает
/// вызывающий: у `install` после проверки есть что ещё сказать (адреса
/// стенда), и уходить отсюда исключением значило бы их не напечатать.
fn check(ctx: &Ctx) -> Result<usize> {
    println!("Проверка среды:");
    let checks = verify::run(ctx);
    common::check::print(&checks);
    let (p, f) = verify::summary(&checks);
    let path = verify::report(ctx, &checks)?;
    println!();
    println!("Проверок пройдено {p}, провалено {f}. Отчёт: {}", path.display());
    Ok(f)
}

#[cfg(test)]
mod phrase_tests {
    use super::*;

    #[test]
    fn the_verb_agrees_with_the_number_of_failures() {
        assert_eq!(failed_checks_phrase(1), "1 проверка не прошла");
        assert_eq!(failed_checks_phrase(2), "2 проверки не прошли");
        assert_eq!(failed_checks_phrase(5), "5 проверок не прошли");
        // Одиннадцать — «проверок не прошли», несмотря на единицу в конце.
        assert_eq!(failed_checks_phrase(11), "11 проверок не прошли");
        assert_eq!(failed_checks_phrase(21), "21 проверка не прошла");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пара читается в обеих формах. Через пробел человек пишет чаще, и отказ
    /// на такой строке был бы придиркой к форме там, где сказано всё.
    #[test]
    fn a_change_pair_reads_with_an_equals_sign_or_a_space() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pairs(&v(&["port=4000"])).unwrap(), [("port".into(), "4000".into())]);
        assert_eq!(pairs(&v(&["port", "4000"])).unwrap(), [("port".into(), "4000".into())]);
        assert_eq!(
            pairs(&v(&["expose", "0.0.0.0", "port=4000"])).unwrap(),
            [("expose".into(), "0.0.0.0".into()), ("port".into(), "4000".into())],
            "формы можно смешивать в одной строке"
        );
        // Значения-то нет — и об этом говорится прямо, с обеими формами в совете.
        let e = pairs(&v(&["expose"])).unwrap_err().to_string();
        assert!(e.contains("expose=<значение>") && e.contains("expose <значение>"), "{e}");
        // Пустое значение — это значение: так ключ и сбрасывают обратно.
        assert_eq!(pairs(&v(&["expose="])).unwrap(), [("expose".into(), "".into())]);
    }
}
