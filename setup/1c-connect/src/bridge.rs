//! What answers on the other side of a forwarded channel: for 777N, a fresh
//! mcp-1c process on stdio; for 779N, the local web server. Nothing listens
//! on this machine — the channel is the connection.

use std::process::Stdio;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// A plain relay to a local TCP port (the web server behind 779N; the
/// connector's own MCP port when the base is on the other side). A port
/// that does not answer is reported, not swallowed: from the container it
/// looks exactly like a tunnel fault, and only this side can tell.
///
/// `absent` — чего на порту не оказалось и что с этим делать, СЛОВАМИ ВЫЗЫВАЮЩЕГО: копировщик один на обе трубы, а чинит человек
/// разное (поднять публикацию базы — или включить доступ к 1С, см. `ops_host::NO_LOCAL_ACCESS`), и выдумывать за вызывающего совет
/// здесь было бы ложью одному из двух.
pub async fn pipe_tcp<S>(stream: S, port: u16, absent: &str) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut tcp =
        tokio::net::TcpStream::connect(("127.0.0.1", port)).await.map_err(|e| format!("порт {port} не отвечает ({e}) — {absent}"))?;
    let mut stream = stream;
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
    Ok(())
}

/// Мост, которому вести вызов НЕКУДА: ребёнка он не поднимает и не пытается — каждому запросу агента отвечает причиной
/// (`degraded_reply`, те же слова и те же формы ответа), пока агент не отключится.
///
/// **Заведён починкой 25.11 и закрывает вторую дорогу того же молчания.** Отказы трубы в канал (`peer::pipe_calls`: партнёра нет,
/// книга не открылась, связь с той стороной не держится) говорились В ЖУРНАЛ, а поток агента просто ронялся — агент показывал
/// человеку «сервер отключился», и ни причины, ни того, что причина названа, человек не узнавал. Теперь оба пути к мосту (поток
/// подкоманды `mcp` и местный порт) при одном и том же «вести некуда» отвечают агенту словами.
///
/// `'static` и `Send` здесь не нужны (своей задачи функция не заводит), и это нарочно: зовущему хватает `&mut` своего потока,
/// который он потом закроет сам.
pub async fn refuse_calls<S>(stream: S, said: &str)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sr, mut sw) = tokio::io::split(stream);
    let mut f = Framer::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match sr.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        for fr in f.push(&buf[..n]) {
            let Frame::Line(l) = fr else { continue };
            // `inject = false`: своих инструментов у этой трубы нет (они живут у моста vrunner той стороны), значит `tools/list`
            // получит отказ словами, а не пустой список.
            if let Some(reply) = degraded_reply(&l, false, said) {
                if sw.write_all(&reply).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// `mcp-1c.exe` as the bridge starts it: the kit's binary, the developer's
/// base. Путь — через `ops_host::mcp_exe`, а не повторён здесь: второй
/// экземпляр той же строки был ровно той болезнью, из-за которой перенос
/// `mcp-1c` в свою папку комплекта требовал правки в двух местах.
pub fn mcp_command(cfg: &crate::cfg::Cfg, kit: &common::kit::Kit) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(crate::ops_host::mcp_exe(kit));
    // Пароль — переменной окружения, а ключ `--password` убран физически, не
    // просто продублирован переменной рядом: командная строка процесса на
    // Windows видна любому процессу пользователя (`tasklist`, `wmic`,
    // диспетчер задач), а замер задачи 0 (`task-0-report.md`) показал, что у
    // `mcp-1c` КЛЮЧ ПЕРЕБИВАЕТ переменную (`internal/config/config.go`,
    // `cfg := config.Load()` и только потом перезапись из флага) — оставь
    // `--password` рядом с переменной, и он победил бы её, обнулив всю
    // правку. `--base`/`--user`/`--dump`/`--profile`/`--toolset`/`--access`
    // остаются ключами по другой причине — они не секреты, и переписывать их
    // в переменные нет смысла. `--quiet` среди них больше нет (задача 4
    // плана «тонкий срез ценности», шаг 0): комплект теперь несёт сборку
    // форка (`v1.6.0-14-g02d0fee`), а форк этого ключа не знает вовсе —
    // замер ведущего 2.11 прямым запуском `--help` и ночная проба
    // `probe-tools.py` показали, что снятие безопасно: форк по stdio без
    // `--quiet` не сыплет посторонних строк в поток, `tools/list`
    // разбирается как положено.
    //
    // `--profile` — вид конфигурации базы (`Cfg::configuration()`): пусто ⇒
    // `auto`, ребёнок сам угадывает вид по составу конфигурации.
    //
    // `--toolset`/`--access` — какой набор инструментов поднимает ребёнок и
    // какой у него потолок записи (задача 3 плана «тонкий срез ценности»,
    // замер `docs/research/2026-11-02-measured-tool-lists.md`): при
    // `read_only` пишущие инструменты у ребёнка вообще не регистрируются
    // (`server/server.go` форка), и фильтра `tools/list` на нашей стороне
    // нет и не будет — потолок несёт сам ребёнок.
    //
    // `unwrap_or` у `--profile`/`--toolset` ниже — НЕ «значения уже
    // проверены `validate()`», как уверяла прежняя редакция этого
    // комментария (круг исправления финального ревью, С3 — довод был
    // принят на слово и не выдержал прохода по коду). Эта функция сама
    // ничьих значений не проверяет и `Result` не возвращает нарочно —
    // проверяет ОБЁРТКА, `mcp_command_guarded` ниже, и именно через неё
    // идут все живые вызывающие (`session.rs` — оба порта, `mcp` и
    // `vrunner`, хотя второй `configuration`/`toolset`/`access` не
    // спрашивает вовсе). Прямой вызов этой функции в живом коде отсутствует
    // — он остался только у тестов этого модуля, которым страж не нужен и
    // не должен менять подписи их `Cfg`.
    //
    // Это важно именно потому, что `Cfg` сюда попадает НЕ всегда проверенным:
    // окно читает файл параметров через `Cfg::load_unchecked` (`gui/mod.rs`
    // при запуске, `gui/window.rs::reread_and_recheck` при каждом показе
    // флайаута) — `validate()` эта дорога не зовёт вовсе — и кладёт
    // прочитанное прямо в живую ячейку сеанса (`gui::adopt_cfg` →
    // `Session::update_cfg`), минуя сохранение (`validate()` стоит только в
    // `save_host`). Опечатка в `toolset`/`configuration`, вписанная в toml
    // руками, доходит до этой функции как есть — без обёртки ниже
    // `unwrap_or` тут глушил бы её молча, подставляя `auto`/`business`.
    // `access()` эту защиту не разделяет и не должна: `&str`, не `Result` —
    // неизвестный потолок у него идёт ребёнку как есть, и форк отказывает
    // по нему сам, громко (`mcp-1c`: `ParseAccessMode`, `os.Exit(1)`,
    // измерено по исходнику форка).
    c.args([
        "--base",
        &cfg.base_url(),
        "--user",
        &cfg.current().db_user,
        "--profile",
        cfg.configuration().unwrap_or("auto"),
        "--toolset",
        cfg.toolset().unwrap_or("business"),
        "--access",
        cfg.access(),
    ]);
    c.env("MCP_1C_PASSWORD", &cfg.current().db_password);
    // Только свой каталог выгрузки, не записанное умолчание: см.
    // `Cfg::dump_override`.
    if let Some(dump) = cfg.dump_override() {
        c.args(["--dump", dump]);
    }
    // cwd — состояние, не комплект: путь к программе выше абсолютный, от
    // текущего каталога ничего не ищется, а комплект в образе только для
    // чтения — если mcp-1c однажды решит что-то положить рядом с собой, он
    // положит это туда, где писать можно (на Windows это тот же комплект).
    c.current_dir(kit.state());
    c
}

/// `mcp_command`, но со стражем перед сборкой (круг исправления 2, пункт 1,
/// находка автоматической проверки безопасности): это главная дорога, несущая
/// пароль базы — `MCP_1C_PASSWORD` переменной окружения — и она важнее трёх
/// уже закрытых (`verify.rs`, `Extension::state`/`apply`). Владелец локального
/// порта не наш httpd — команда не собирается вовсе, пароль в окружение не
/// попадает. `mcp_command` остаётся отдельной, чистой сборкой без похода на
/// диск/в сеть — её держит `the_install_command_passes_the_password_as_a_flag`
/// и соседние тесты, которым страж не нужен и не должен менять сигнатуру.
///
/// Круг исправления финального ревью, С3: та же причина, по которой здесь
/// стоит страж владельца порта, требует и проверки значений, которые
/// `mcp_command` сама не проверяет (`configuration()`/`toolset()`) — эта
/// функция единственная стоит перед КАЖДЫМ живым вызывающим, независимо от
/// того, каким путём непроверенный `Cfg` до неё добрался (путей несколько,
/// см. докстроку `mcp_command`). Отказ — текстом самого метода, со списком
/// допустимых значений: человек уже видел его у `validate()`, повторять
/// своими словами незачем. `access()` сюда не идёт — у него нет `Result`, и
/// опечатку в потолке записи отказывает сам ребёнок (см. докстроку
/// `mcp_command`).
pub fn mcp_command_guarded(cfg: &crate::cfg::Cfg, kit: &common::kit::Kit) -> Result<tokio::process::Command, String> {
    cfg.configuration()?;
    cfg.toolset()?;
    // Три исхода, не два (круг исправления, последний по этой функции):
    // `NotPublished` — публикация не поднята, и ребёнку незачем стартовать
    // с паролем к порту, на котором ничего нет. Команда не собирается, тем
    // же `Err`, что и обычный отказ стража, но своим текстом — человек
    // чинит другое (поднять публикацию, не искать чужой процесс).
    match crate::publication::guard_own_listener(cfg, kit) {
        crate::publication::Guard::Ours => Ok(mcp_command(cfg, kit)),
        crate::publication::Guard::Refuse(reason) => Err(reason),
        crate::publication::Guard::NotPublished => {
            Err(format!("порт {}: публикация базы ещё не поднята — сначала опубликуйте её", cfg.http_port()))
        }
    }
}

/// Процесс `vrunner-mcp` из инструментов на машине: cwd — проект, библиотеки
/// oscript находит сам (`lib.system = ../lib`), git — из `tools` через PATH,
/// подключение к базе — переменными (не в командной строке).
pub fn vrunner_command(cfg: &crate::cfg::Cfg, tools: &std::path::Path) -> tokio::process::Command {
    use crate::ops_host::{git_exe, ib_switch, oscript_exe, vrunner_lib};
    let lib = vrunner_lib(tools);
    let mut c = tokio::process::Command::new(oscript_exe(tools));
    c.arg(lib.join("vanessa-runner").join("src").join("mcp.os"));
    c.current_dir(&cfg.current().project);
    // oscript first: vrunner-mcp runs long commands as background tasks by
    // re-executing `oscript` from PATH; then the kit's git.
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut path = oscript_exe(tools).parent().map(|p| p.as_os_str().to_owned()).unwrap_or_default();
    path.push(sep);
    path.push(git_exe(tools).parent().map(|p| p.as_os_str().to_owned()).unwrap_or_default());
    path.push(sep);
    path.push(std::env::var_os("PATH").unwrap_or_default());
    c.env("PATH", path);
    // Версия платформы — одна на всех: ту, что выбрала лестница 1С
    // (`platform::resolve`), получает и vanessa-runner. Без этого он выбирает
    // сам, и на машине с несколькими версиями Конфигуратор из `cf_decompile`
    // мог оказаться не той платформы, что публикация и отметка выгрузки
    // (опция `v8version`, окружение `VRUNNER_V8VERSION` — проверено по
    // исходникам vanessa-runner в комплекте).
    if let Ok(choice) = crate::ops_host::platform_choice(cfg) {
        c.env("VRUNNER_V8VERSION", &choice.version);
    }
    c.env("VRUNNER_IBCONNECTION", ib_switch(&cfg.current().base_path));
    c.env("VRUNNER_DBUSER", &cfg.current().db_user);
    c.env("VRUNNER_DBPWD", &cfg.current().db_password);
    c.env("GIT_TERMINAL_PROMPT", "0");
    // Экран Конфигуратору даёт коннектор, а не вызывающий: через эту команду
    // идут `cf_decompile`/`cf_load`, а vanessa-runner поднимает ими
    // Конфигуратор — оконную программу. Без экрана `1c-connect export` из
    // командной строки падал с «Unable to initialize GTK+ or connect to the
    // windowing system», код 255 (замер 2026-10-20 в контейнере). На Windows
    // `with_display` возвращает команду как была.
    crate::ops_host::with_display(c.into_std()).into()
}

use crate::jsonrpc::{self, Frame, Framer, Route};
use crate::session::Live;
use crate::SUBJECT;
use common::kit::Kit;
use common::{Event, Sink};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// Общее начало обоих отказов «MCP выключены» — с советом включить и с
/// причиной замка. Тестам гейта важен сам отказ, а не его хвост, и смотрят они
/// сюда: иначе каждый из них зависел бы от того, заперт ли сейчас замок.
pub const DISABLED_PREFIX: &str = "Доступ к 1С выключен в 1c-connect";

/// Когда свой раннер последний раз что-то сказал, в секундах эпохи (0 — ни
/// разу за этот запуск программы).
///
/// Заведено для проверки состояния. Холодный старт `mcp.os` — 28 с (замер
/// 21.10 в контейнере), а бюджет готовности 20 с, поэтому проба, поднимавшая
/// ВТОРОЙ раннер, не успевала никогда: окно писало «vrunner-mcp не проверено»
/// ровно в то время, когда свой раннер отвечал агенту мгновенно. А во время
/// долгой операции второй процесс ещё и отвечал ошибкой, и человек читал
/// приговор исправным инструментам (леджер комплекта, пункты 17 и 19).
static RUNNER_REPLY: AtomicU64 = AtomicU64::new(0);

fn epoch_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Свой раннер подал голос. Зовётся на каждый кадр от ребёнка: любой кадр —
/// доказательство, что процесс жив и говорит, а большего факту и не нужно.
pub fn note_runner_reply() {
    RUNNER_REPLY.store(epoch_secs(), Ordering::Relaxed);
}

/// Сколько назад свой раннер подавал голос; `None` — ни разу за этот запуск.
pub fn runner_answered_ago() -> Option<std::time::Duration> {
    match RUNNER_REPLY.load(Ordering::Relaxed) {
        0 => None,
        // Насыщение, а не вычитание со знаком: часы на машине могут
        // перевести назад, и отрицательная давность здесь обернулась бы
        // огромным числом вместо нуля.
        t => Some(std::time::Duration::from_secs(epoch_secs().saturating_sub(t))),
    }
}

/// Текст отказа на вызов инструмента, пока переключатель «MCP» в окне выключен.
pub const DISABLED_TEXT: &str = "Доступ к 1С выключен в 1c-connect: включите переключатель в окне";

/// Почему обслуживание не идёт, пока оно не идёт: причина холодного замка
/// (`gui::gate::cold_gate`) или отказ, который его погасил (занят порт, не
/// поднялась публикация). Порты в локальном режиме подняты всегда, и вызов
/// инструмента получает отказ — но MCP не выключены человеком, и в тексте
/// отказа обязана ехать причина: иначе ни агент, ни человек не узнают, что
/// править (спека, «Пока замок заперт, агент получает отказ с причиной»).
/// Отказ публикации сюда доезжает по той же надобности: человек ничего не
/// выключал, и «включите переключатель» было бы советом не по делу
/// (находка N2 повторного ревью).
///
/// ponytail: глобал на процесс — окно и мост живут в одном процессе, а
/// `Rules` собирают четверо (окно, `listen`, тесты); понадобится второй
/// независимый мост — поле `Arc` рядом с `enabled`.
static OFF_REASON: Mutex<Option<String>> = Mutex::new(None);

/// Окно пересчитало замок (`gui::refresh_gate`). Отравленный замок не
/// страшен: читаем и пишем короткую строку, рвать из-за неё отказы агенту
/// незачем.
pub fn set_off_reason(reason: Option<String>) {
    *OFF_REASON.lock().unwrap_or_else(|e| e.into_inner()) = reason;
}

pub fn off_reason() -> Option<String> {
    OFF_REASON.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Текст отказа: без замка — прежний («включите переключатель»), с замком —
/// его причина, потому что включать нечего и совет был бы ложью.
pub fn disabled_text(reason: Option<&str>) -> String {
    match reason {
        Some(why) => format!("{DISABLED_PREFIX}: {why}"),
        None => DISABLED_TEXT.to_string(),
    }
}

/// Текст отказа на вызов (и на пустой `tools/list` в части белого списка
/// `[host] tools`) канала vrunner, пока потолок записи — «только чтение».
/// Причина другая, чем у выключенных MCP (`disabled_text`), и читатель
/// чинит другое: там дело в переключателе «MCP», здесь — в переключателе
/// «Запись в базу». Решение владельца 2.11: под этим потолком канал vrunner
/// не предлагает инструментов из `[host] tools` (`cf_load`,
/// `infobase_delete` и прочие, что меняют данные В БАЗЕ) — своего списка
/// «какие из НИХ пишут» не заводим, расхождение с реальностью дало бы
/// молчаливо неверный результат в обе стороны. Свои git-инструменты
/// (`project_status`/`pull`/`push`) этот текст не касается вовсе — они не
/// про базу (круг исправления, находка владельца: граница потолка —
/// «данные в базе», не «любая запись где угодно»), и права «Запись данных»
/// не спрашивают ни в одном положении (см. `Route::OurCall`). Своё право у
/// них своё — «Обмен файлами проекта», и отказ ему говорится своими
/// словами (`PROJECT_FILES_TEXT` ниже).
pub const VRUNNER_CEILING_TEXT: &str = "запись данных не разрешена: инструментов, меняющих данные в информационной базе, этот канал не предлагает. База на этом компьютере — включите «Запись в базу» → «Чтение и запись»; база чужая — попросите право «Запись данных» у того, у кого она стоит";

/// Доступа к базе нет вовсе — отказ на ЛЮБОЙ дороге, включая обмен файлами
/// проекта (задача 2б).
///
/// Текст свой, а не общий с потолком записи, потому что человек чинит
/// другое: там право выдано, но запись данных под ним не разрешена, а здесь
/// приговора нет ни на одно умение — доступ не предоставлен, отозван или
/// агенты не подключены к базе этого компьютера. Три эти случая дверь
/// отвечает одним словом нарочно (`door::may`), и различать их здесь нечем.
pub const NO_ACCESS_TEXT: &str = "доступ к информационной базе не предоставлен: ни её данных, ни файлов её каталога проекта этот вызов не получит. Попросите доступ у того, у кого стоит база, и подключитесь заново";

/// Доступ приостановлен — отказ на любой дороге, и сказанный ПРЯМО.
///
/// Отдельно от «не предоставлен» по требованию замысла (раздел 7): та
/// сторона вправе знать правду. Скрой приостановку за общим отказом — и
/// человек пойдёт чинить сеть, а кончит входом по новому коду доступа.
///
/// **Сегодня этот приговор недостижим ни на одной дороге, и это принято
/// владельцем** (сомнение 1 задачи 2б): приостановка — рычаг новой модели, а
/// переходник книги рёбер приостановленных прав не строит вовсе
/// («зачисленное — действует», `access::from_live`). Оживёт он задачей 3,
/// вместе с настоящей книгой. Текст и ветвь стоят здесь потому, что матч по
/// приговорам исчерпывающий: день, когда приостановка появится, не должен
/// быть днём, когда её молча прочтут как «запись не разрешена».
pub const PAUSED_TEXT: &str = "доступ к информационной базе приостановлен: тот, у кого она стоит, приостановил его и может возобновить. Позвоните ему и повторите вызов после возобновления";

/// Права «Обмен файлами проекта» у этого доступа нет.
///
/// **Причин сегодня две, и текст называет обе.** Переходник книги рёбер
/// выдаёт это право там, где у карточки задан каталог проекта
/// (`access::allowed_by`), — то есть «каталога нет» и «право не выдали»
/// доезжают сюда одним приговором, и отличить их нечем. Разведёт их задача
/// 6, когда права доступа станут своими записями; до тех пор молчать об
/// одной из причин значило бы послать половину читателей чинить не то.
pub const PROJECT_FILES_TEXT: &str = "обмен файлами проекта не разрешён: права «Обмен файлами проекта» у этого доступа нет. База на этом компьютере — задайте каталог проекта в настройках; база чужая — попросите это право у того, у кого она стоит";

/// Тот же счёт, что в `handle_request` (`off`), но отдельной функцией:
/// `pipe_jsonrpc` спрашивает его не на каждый вызов, а на каждый такт
/// проверки рестарта — не ради вызова агента, а чтобы решить, жить ребёнку
/// дальше или уйти в спячку (`EpochEnd::Dormant`).
fn mcp_is_off(enabled: &AtomicBool) -> bool {
    matches!(crate::licence::state_now(), crate::licence::State::Expired) || !enabled.load(Ordering::Relaxed)
}

/// Пересборка команды запуска агента по текущим параметрам. Тип назван,
/// потому что дословно повторялся в трёх местах (`Rules`, `Rules::new`,
/// `session.rs`) и читался хуже, чем называется.
///
/// `Result`, а не голая команда (круг исправления 2, пункт 1): замыкание
/// `mcp` (`session.rs::Serve::dispatch`) заводит `mcp_command_guarded`, и
/// страж перед сборкой обязан уметь сказать «нет» — чужой владелец порта —
/// не породив команду вовсе. Замыкание `vrunner` (та же сигнатура, страж ему
/// не нужен) просто заворачивает результат в `Ok`.
pub type Rebuild = Arc<dyn Fn(&crate::cfg::Cfg) -> Result<tokio::process::Command, String> + Send + Sync>;

/// Правила моста на одно соединение. Строка подключения, её пользователь и
/// каталог проекта здесь не лежат готовыми — они читаются из `live` на
/// каждый вызов (см. `handle_request`), а не однократно при подключении:
/// Zed держит это соединение весь сеанс и сам не переподключается, так что
/// однократного чтения было бы недостаточно, чтобы «Сохранить» подействовало.
pub struct Rules {
    pub live: Live,
    /// Как пересобрать команду ребёнка на свежих параметрах, когда `live`
    /// сменился под работающим соединением. `None` — рестарт недоступен
    /// (один ребёнок на всю жизнь соединения, как было раньше): так у
    /// вызывающих, которым смена параметров на ходу не нужна (`listen.rs`,
    /// тесты), — ничего не меняется.
    pub rebuild: Option<Rebuild>,
    /// Каталог инструментов на машине — только для своих инструментов
    /// (`project::Project::from_cfg`).
    pub tools_dir: std::path::PathBuf,
    pub configurator_running: Arc<dyn Fn() -> usize + Send + Sync>,
    /// Переключатель «MCP включены» окна — общий на оба порта одного сеанса.
    /// Выключен — каждый вызов инструмента получает отказ, не доходя до
    /// ребёнка; `initialize`, `tools/list`, уведомления и отмены идут как
    /// обычно, иначе Zed остался бы без ответа и счёл сервер упавшим.
    pub enabled: Arc<AtomicBool>,
    /// Подмешивать ли свои инструменты (`project_status`/`pull`/`push`) в
    /// список и исполнять их здесь же: `true` у vrunner-mcp (778N), `false`
    /// у mcp-1c (777N) — там нет ни белого списка инструментов, ни наших.
    pub inject: bool,
    /// Комплект — затем, что книгу рёбер собирают из настроек И книги допуска, а последняя живёт в каталоге состояния. Читается она на КАЖДОЕ решение, тем же правилом, которым дверь всегда перечитывала разрешения: отзыв обязан действовать немедленно.
    pub(crate) kit: Kit,
    /// Кто спрашивает и на что согласился — одной вещью (`access::Asking`, там и довод, почему вместе). Кладётся конструктором из `session::Incoming`, где случаи и различаются; по признакам здесь не собирается, иначе «агенты этого компьютера» однажды досталось бы потоку с другой машины (находка 11.11, `f36f5cb`).
    pub(crate) asking: crate::access::Asking,
}

impl Rules {
    /// Мост 778N: `vrunner-mcp`. Белый список из `[host] tools`, свои
    /// инструменты подмешиваются в `tools/list` и исполняются мостом.
    pub fn for_vrunner(
        live: Live,
        tools_dir: std::path::PathBuf,
        rebuild: Rebuild,
        configurator_running: Arc<dyn Fn() -> usize + Send + Sync>,
        enabled: Arc<AtomicBool>,
        kit: Kit,
        asking: crate::access::Asking,
    ) -> Rules {
        // Поля потолка той машины здесь больше нет: объявление приезжает умениями (`agreed`), а складывает его с выданным одна
        // функция — `access::can`. Держи правила ещё и потолок, у одного вопроса снова стало бы два носителя — ровно то, чем была
        // дыра 11.11 (`f36f5cb`). Ключ `--access` у ребёнка `mcp-1c` берёт потолок не отсюда (`session::tightened`).
        Rules { live, rebuild: Some(rebuild), tools_dir, configurator_running, enabled, inject: true, kit, asking }
    }

    /// Мост 777N: `mcp-1c`. Голый проброс — ни белого списка инструментов,
    /// ни наших, ни аргументов подключения. Без рестарта и без «живых»
    /// параметров по умолчанию — вызывающий, которому они нужны (`Serve::dispatch`),
    /// подставляет свои `live`/`rebuild` в уже созданное значение, поля для
    /// этого публичные.
    pub fn for_mcp(enabled: Arc<AtomicBool>, kit: Kit, asking: crate::access::Asking) -> Rules {
        Rules {
            live: Live::new(crate::cfg::Cfg::default()),
            rebuild: None,
            tools_dir: std::path::PathBuf::new(),
            configurator_running: Arc::new(|| 0),
            enabled,
            inject: false,
            kit,
            asking,
        }
    }
}

/// Подключение к базе и её пользователь как аргументы инструмента vrunner:
/// `vrunner-mcp` читает их отсюда, а не из переменных окружения. Пустой
/// пароль не передаётся — иначе платформа получит `/P` с пустым значением.
/// Зовётся на каждый подходящий вызов (см. `handle_request`), а не один раз
/// на соединение — иначе смена базы не дошла бы до уже открытого у Zed порта.
/// `db-pwd` здесь не ключ командной строки процесса: это поле аргумента
/// JSON-RPC `tools/call`, и уходит оно в трубу stdin уже запущенному
/// `vrunner-mcp` — `tasklist`/диспетчер задач его не видят, так что заботы
/// задачи 5 (пароль не в командной строке) это место не касается.
pub fn connection_args(cfg: &crate::cfg::Cfg) -> Value {
    let mut a = serde_json::json!({"ibconnection": crate::ops_host::ib_switch(&cfg.current().base_path), "db-user": cfg.current().db_user});
    if !cfg.current().db_password.is_empty() {
        a["db-pwd"] = Value::String(cfg.current().db_password.clone());
    }
    a
}

/// Сколько процессов платформы запущено на машине: Конфигураторы и толстые
/// клиенты (`1cv8.exe`) и тонкие (`1cv8c.exe`) — файловую базу держит любой.
///
/// Список имён на Windows берёт `sysinfo`, а не `tasklist` (Important 4.5
/// ревью задач 5+6): полный `tasklist` стоил 330–510 мс (замер ревью на
/// машине владельца, медиана трёх прогонов), и это спрашивается на каждом
/// такте. `sysinfo` читает те же имена ядром, без подпроцесса.
///
/// ponytail: 10–30 мс `sysinfo` — наш потолок; станут дороги — следующий шаг
/// `CreateToolhelp32Snapshot` напрямую.
pub fn configurator_count() -> usize {
    #[cfg(target_os = "linux")]
    {
        linux_platform_count()
    }
    #[cfg(windows)]
    {
        use sysinfo::{ProcessRefreshKind, RefreshKind, System};
        // Обновляем только список процессов: ни памяти, ни дисков, ни
        // процессоров нам не нужно, а каждая лишняя группа — лишнее чтение.
        let sys = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
        count_platform(sys.processes().values().map(|p| p.name().to_string_lossy()))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    0
}

/// Сколько процессов платформы живёт на этой машине — по `/proc`, без
/// внешних программ.
///
/// До 25.10.2026 счётчик на Linux всегда возвращал ноль, то есть на стенде мы
/// не знали ничего. Из-за этого окно советовало «1c-connect install» человеку,
/// у которого база просто открыта в Предприятии: учебная платформа держит
/// один сеанс, HTTP-сервис в базу не попадает, и совет был не про ту беду
/// (заказчик 25.10, STATUS пункт 27).
///
/// `comm` обрезан ядром до 15 символов — нашим именам хватает с запасом.
#[cfg(target_os = "linux")]
fn linux_platform_count() -> usize {
    let Ok(dir) = std::fs::read_dir("/proc") else { return 0 };
    dir.filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit()))
        .filter(|e| {
            let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
            is_platform_process(comm.trim())
        })
        .count()
}

/// Имя процесса платформы: толстый клиент, тонкий и их учебные двойники.
/// Чистая — тест подаёт имена строками.
pub(crate) fn is_platform_process(name: &str) -> bool {
    matches!(name, "1cv8" | "1cv8c" | "1cv8t" | "1cv8ct")
}

/// Сколько в списке имён процессов — платформенные. Правило отбора то же, что
/// и на Linux (`is_platform_process`): список платформенных процессов один на
/// обе системы, и учебные двойники в нём есть; `.exe` на Windows отбрасывается.
/// Источник имён сменился с `tasklist /FO CSV` на `sysinfo`
/// (`configurator_count`) — само правило нет.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn count_platform<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> usize {
    names
        .into_iter()
        .filter(|name| {
            let name = name.as_ref();
            is_platform_process(name.strip_suffix(".exe").unwrap_or(name))
        })
        .count()
}

/// id → (id, список допущенных инструментов, действовавший на момент
/// запроса) — ответ на `tools/list` обязан фильтроваться тем же списком,
/// каким был отфильтрован сам запрос, даже если параметры успели смениться
/// до того, как ребёнок ответил.
type Pending = Arc<Mutex<HashMap<String, (Value, Vec<String>)>>>;
type Running = Arc<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>;

fn key(id: &Value) -> String {
    id.to_string()
}

/// Общий мост на оба порта: `stream` ↔ процесс (`vrunner-mcp` на 778N,
/// `mcp-1c` на 777N), построчно. У 778N `tools/list` переписывается, чужие
/// и наши инструменты перехватываются; у 777N (`Rules::for_mcp`) — голый
/// проброс. Переключатель «MCP» выключен — любой `tools/call` получает
/// отказ, не доходя до ребёнка. В канал пишет один писатель — за `out_tx`.
///
/// Zed держит одно соединение на весь сеанс и сам никогда не переподключается
/// — поэтому строка подключения, её пользователь и каталог проекта читаются
/// не один раз при приёме соединения, а на каждый запрос (`rules.live`, см.
/// `handle_request`). Для аргументов вызова и своих инструментов этого
/// достаточно; но окружение и рабочий каталог самого ребёнка задаются при
/// его запуске и не переживают правку на лету. Если у `rules` есть
/// `rebuild` и параметры сменились под работающим соединением, функция сама
/// завершает текущего ребёнка и поднимает нового по `rebuild` — но только на
/// следующем запросе, застающем её свободной (`in_flight == 0`); вызов, уже
/// ушедший ребёнку, спокойно доигрывает со старыми параметрами. Без
/// `rebuild` (`Rules::for_mcp` без доустройки) — один ребёнок на всю жизнь
/// соединения, как и было.
/// `on_exit(code, by_us, tail)`: `code` — код выхода ребёнка (`-1`, если его
/// сняли сигналом и кода нет вовсе), `by_us` — сняли его МЫ, потому что агент
/// отключился, а ребёнок не ушёл за 5 с по закрытию входа, `tail` — последние
/// строки его stderr (бывает пустым: ребёнок мог не сказать ничего).
///
/// Три величины, а не две, по живому случаю 25.10: в журнале стенда висело
/// «mcp-1c завершился с кодом -1: » — двоеточие есть, причины нет. На деле это
/// была наша же уборка: агент закрыл соединение, `grace_kill` закрыл ребёнку
/// вход, тот за пять секунд не вышел, и мы сняли его сигналом. Код `-1` при
/// этом означает «кода нет, снят сигналом» — то есть строка пугала человека
/// нашим собственным штатным действием.
///
/// `cmd: Result<...>`, не голая команда (круг исправления 2, пункт 1):
/// страж (`bridge::mcp_command_guarded`) может отказать ДО того, как команда
/// родилась — чужой владелец локального порта, — и это не повод не поднимать
/// мост вовсе (агент видел бы мёртвый порт), а повод отвечать каждому вызову
/// честным отказом (`degraded_reply`) и пробовать снова на следующем, как и
/// при обычной неудаче `spawn()`.
pub async fn pipe_jsonrpc<S>(
    stream: S,
    cmd: Result<tokio::process::Command, String>,
    rules: Rules,
    log: Sink,
    on_exit: impl FnOnce(i32, bool, String),
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sr, mut sw) = tokio::io::split(stream);
    // Bounded: a multi-megabyte report waits for the tunnel instead of piling
    // up in memory while it stalls.
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    // Ответы ребёнка на tools/list, которых ещё ждут; ключ — id как JSON.
    // Общие на всё соединение, не на одного ребёнка: к моменту рестарта они
    // в любом случае пусты (см. `in_flight` ниже).
    let pending: Pending = Arc::default();
    let running: Running = Arc::default();
    let rules = Arc::new(rules);
    // Один Warn в журнал на «строка от агента не опознана, пока MCP
    // выключены» за всё соединение: иначе баннер или keepalive, повторяющийся
    // на каждой строке, залил бы журнал человеку одинаковыми записями.
    let mcp_off_warned = Arc::new(AtomicBool::new(false));
    // Сколько запросов уже ушло текущему ребёнку и не получило ответа — пока
    // не ноль, смена параметров его не трогает: середина чужого вызова
    // никому не достаётся, ни старому, ни новому.
    let in_flight = Arc::new(AtomicU64::new(0));
    // Рукопожатие этого соединения (`initialize` и, если пришёл, следующий
    // за ним `notifications/initialized`) — переигрывается свежему ребёнку
    // при рестарте (см. `replay_handshake`), иначе тот, будучи обычным
    // MCP-сервером, вправе отказать первому же `tools/call`.
    let handshake: HandshakeCell = Arc::default();
    // id переигранного `initialize`, чей ответ агенту не нужен (свой он уже
    // получил) — `from_child` ниже сам его не пропустит.
    let swallow: Swallow = Arc::default();
    let who = if rules.inject { "vrunner-mcp" } else { "mcp-1c" };

    let writer = tokio::spawn(async move {
        while let Some(b) = out_rx.recv().await {
            if sw.write_all(&b).await.is_err() {
                break;
            }
        }
        let _ = sw.shutdown().await;
    });

    /// Чем закончился разговор с одним конкретным ребёнком.
    enum EpochEnd {
        /// Канал к агенту закрылся.
        AgentEof,
        /// Не удалось записать ребёнку (его stdin закрылся) — тот же итог.
        WriteFailed,
        /// Ребёнок вышел сам.
        ChildExited(std::io::Result<std::process::ExitStatus>),
        /// Параметры сменились, и ни один вызов не висит без ответа: поднять
        /// нового ребёнка на свежих параметрах, не трогая само соединение.
        Restart,
        /// MCP выключили (переключателем или сроком лицензии), и ни один
        /// вызов не висит без ответа: отпустить ребёнка — `mcp-1c`/
        /// `vrunner-mcp` и всё его дерево уходят той же уборкой, что и при
        /// `AgentEof` (`grace_kill` + `drop(job)`) — а само соединение
        /// остаётся: решение владельца 31.10, «выключили MCP — уходит то,
        /// что тяжело».
        Dormant,
    }

    let mut f = Framer::new();
    let mut buf = vec![0u8; 64 * 1024];
    // Строки, уже вынутые из потока агента, но ещё не доставленные ребёнку:
    // при рестарте остаются здесь и уходят уже новому, в своём порядке.
    let mut pending_frames: std::collections::VecDeque<Frame> = std::collections::VecDeque::new();
    let (mut gen, mut cfg) = rules.live.get();
    // Один раз при подъёме канала — не на каждый вызов: разработчик должен
    // узнать сразу, почему vrunner вдруг не предлагает инструментов из
    // `[host] tools`, а не гадать между сломанным vrunner и своим же
    // потолком. Свои git-инструменты (`project_status`/`pull`/`push`) этим
    // потолком не снимаются (см. `VRUNNER_CEILING_TEXT`), и строка об этом
    // не молчит, чтобы разработчик не решил, что и `project_status` исчез.
    //
    // Обещать им РАБОТУ эта строка при этом не вправе: с задачи 2б у них
    // своё право («Обмен файлами проекта»), и отказ в доступе или
    // приостановка закрывают заодно и их (`Route::OurCall`). Поэтому
    // сказано, чем их не снимают, а не что они работают.
    // Спрашивается та же дверь и та же книга, что на вызове (`handle_request`): второй меры права записи в этом файле нет ни одной,
    // даже ради строки журнала. Спроси здесь настройки напрямую — журнал однажды сказал бы одно, а отказ на вызове другое.
    if rules.inject
        && !matches!(
            crate::door::may(&rules.kit, &cfg, &cfg.current().id(), &rules.asking, crate::access::Ability::WriteData),
            crate::access::Verdict::Yes
        )
    {
        log(Event::Say(format!(
            "{who}: запись данных не разрешена, инструменты из списка tools сняты, свои git-инструменты (project_status/pull/push) этим правом не снимаются — у них своё, «Обмен файлами проекта» (включите «Запись в базу» → «Чтение и запись», чтобы вернуть первые)"
        )));
    }
    // Первый ребёнок — тем же `cmd`, что передал вызывающий; следующие (если
    // дело дойдёт до рестарта) — свежей сборкой по `rules.rebuild`.
    let mut next_cmd = Some(cmd);

    let (code, by_us, tail) = 'connection: loop {
        let mut last_logged_error: Option<String> = None;
        // Добывание уже запущенного ребёнка — в своём цикле: отказ СТРАЖА
        // (команда не родилась вовсе — круг исправления 2, пункт 1, чужой
        // владелец локального порта) и неудача самого `spawn()` лечатся ОДНИМ
        // путём — ждём следующий запрос агента, отвечаем ему отказом со
        // словами причины (`degraded_reply`) и пробуем снова на свежих
        // параметрах, не разрывая соединение. Разница между ними — только в
        // ТЕКСТЕ причины, не в поведении: Zed держит это соединение весь
        // сеанс, и разрыв означает для человека ручной перезапуск обоих
        // портов ровно тогда, когда он разбирается с настройками.
        let (is_restart, mut child, job) = 'acquire: loop {
            let is_restart_now;
            let attempt: Result<tokio::process::Command, String> = match next_cmd.take() {
                Some(c) => {
                    is_restart_now = false;
                    c
                }
                None => match &rules.rebuild {
                    Some(rebuild) => {
                        is_restart_now = true;
                        rebuild(&cfg)
                    }
                    // Рестарт только и всегда гейтится наличием `rebuild` (см.
                    // ниже) — сюда попасть без него нельзя; но падать насмерть
                    // вместо непонятного паникующего unwrap лучше честной ошибкой.
                    None => break 'connection (-1, false, "внутренняя ошибка: рестарт без пересборщика команды".to_string()),
                },
            };
            let mut cmd = match attempt {
                Ok(c) => c,
                Err(e) => {
                    if rules.rebuild.is_none() {
                        // Единственная попытка, и повторить её нечем:
                        // разрывать соединение, не выдумывая второй шанс.
                        break 'connection (-1, false, e);
                    }
                    if last_logged_error.as_deref() != Some(e.as_str()) {
                        log(Event::Warn(format!("{who}: {e} — отвечаю отказом вызовам, пока не исправится")));
                        last_logged_error = Some(e.clone());
                    }
                    if wait_and_reply_degraded(&mut sr, &mut buf, &mut f, &mut pending_frames, &handshake, rules.inject, who, &e, &out_tx)
                        .await
                        .is_err()
                    {
                        break 'connection (-1, true, "агент отключился, пока ребёнок не запускался".to_string());
                    }
                    continue 'acquire;
                }
            };
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            crate::job::group(&mut cmd);
            let job_now = crate::job::Job::new();
            match cmd.spawn() {
                Ok(c) => break 'acquire (is_restart_now, c, job_now),
                Err(e) => {
                    if rules.rebuild.is_none() {
                        break 'connection (-1, false, format!("не удалось запустить: {e}"));
                    }
                    let msg = e.to_string();
                    if last_logged_error.as_deref() != Some(msg.as_str()) {
                        log(Event::Warn(format!("{who}: не удалось запустить: {msg} — отвечаю отказом вызовам, пока не исправится")));
                        last_logged_error = Some(msg.clone());
                    }
                    if wait_and_reply_degraded(&mut sr, &mut buf, &mut f, &mut pending_frames, &handshake, rules.inject, who, &msg, &out_tx)
                        .await
                        .is_err()
                    {
                        break 'connection (-1, true, "агент отключился, пока ребёнок не запускался".to_string());
                    }
                    // Следующий ребёнок никогда не видел рукопожатия, даже
                    // если первая попытка была самой первой на этом
                    // соединении — его переиграют ниже (см. `is_restart`).
                    continue 'acquire;
                }
            }
        };
        // Одна проверка на оба несчастья: задание не создалось (`Job::new`
        // отдал `None`) или назначение отказало. Молчать нельзя — такой
        // ребёнок и переживает наш выход (круг 31.10 про осиротевший мост).
        match &job {
            Some(j) if j.assign(&child) => {}
            _ => log(Event::Warn(crate::job::unheld(who))),
        }
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();

        // Ребёнок → агент: своя пара задач на каждого ребёнка (стдин/стдаут
        // предыдущего уже не существуют), но пишут в тот же `out_tx`.
        let from_child = {
            let (out, pending, log, in_flight, inject, swallow) =
                (out_tx.clone(), pending.clone(), log.clone(), in_flight.clone(), rules.inject, swallow.clone());
            tokio::spawn(async move {
                let mut f = Framer::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = match stdout.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    for fr in f.push(&buf[..n]) {
                        // Раннер жив и говорит — это и есть тот факт, за
                        // который проверка состояния раньше платила 28 с
                        // холодного старта второго процесса.
                        note_runner_reply();
                        warn_on_session_limit(&fr, &log);
                        if let Frame::Line(l) = &fr {
                            if let Some(id) = jsonrpc::is_response_with_id(l) {
                                // Ответ на переигранный initialize: клиент уже
                                // получил свой, второй с тем же id сбил бы
                                // Zed с толку, а не относящийся к его вызову.
                                if swallow.lock().unwrap().remove(&key(&id)) {
                                    continue;
                                }
                                dec_in_flight(&in_flight);
                            }
                        }
                        if out.send(rewrite_reply(fr, inject, &pending)).await.is_err() {
                            return;
                        }
                    }
                }
                if let Some(fr) = f.finish() {
                    warn_on_session_limit(&fr, &log);
                    if let Frame::Line(l) = &fr {
                        if let Some(id) = jsonrpc::is_response_with_id(l) {
                            if swallow.lock().unwrap().remove(&key(&id)) {
                                return;
                            }
                            dec_in_flight(&in_flight);
                        }
                    }
                    let _ = out.send(rewrite_reply(fr, inject, &pending)).await;
                }
            })
        };
        let err_tail = tokio::spawn(async move {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s).await;
            let lines: Vec<&str> = s.lines().collect();
            lines[lines.len().saturating_sub(5)..].join("\n")
        });

        // Рестарт: переиграть рукопожатие свежему ребёнку, прежде чем до
        // него дойдёт вызов, который рестарт вызвал — иначе обычный
        // MCP-сервер вправе отказать первому же tools/call как
        // необинициализированному. Неудача переигровки — не повод делать
        // вид, что ребёнок готов: вызов, который ждёт в `pending_frames`,
        // получает честный отказ, а не тишину или ответ от сырого процесса.
        if is_restart {
            let snapshot = handshake.lock().unwrap().clone();
            if (snapshot.initialize.is_some() || snapshot.initialized.is_some())
                && replay_handshake(&mut stdin, &snapshot, &swallow).await.is_err()
            {
                if let Some(Frame::Line(l)) = pending_frames.pop_front() {
                    if let Some(id) = request_id(&l) {
                        let _ = out_tx.send(jsonrpc::text_reply(&id, RESTART_REFUSAL_TEXT, true)).await;
                    }
                }
                log(Event::Warn(format!("{who}: рукопожатие не переигралось свежему ребёнку после смены базы — повторите вызов")));
            }
        }

        // Агент → ребёнок: читается прямо здесь (не в отдельной задаче),
        // чтобы `sr` можно было забрать назад и отдать следующему ребёнку
        // при рестарте — то же самое соединение, другой процесс позади него.
        let end = loop {
            if !pending_frames.is_empty() {
                // Перед каждой строкой, а не только между партиями из
                // одного `read`: иначе первый же запрос после смены
                // параметров ушёл бы ещё старому ребёнку, и рестарт
                // откладывался бы до запроса, который его застанет праздным.
                // Без `rebuild` рестарта вообще не бывает — один ребёнок на
                // всю жизнь соединения, как у `Rules::for_mcp` без доустройки.
                if rules.rebuild.is_some() {
                    if in_flight.load(Ordering::Relaxed) == 0 {
                        // Выключение проверяется первым и первым же решает: пока
                        // MCP выключены, сменившиеся параметры — не повод поднять
                        // ребёнка на новой базе, которому тут же откажут. Их он
                        // получит всё равно — тем же `gen`/`cfg`, перечитанными
                        // перед самым следующим спавном (ниже, выход из спячки).
                        if mcp_is_off(&rules.enabled) {
                            break EpochEnd::Dormant;
                        }
                        let (now_gen, now_cfg) = rules.live.get();
                        if now_gen != gen {
                            gen = now_gen;
                            cfg = now_cfg;
                            break EpochEnd::Restart;
                        }
                    } else if rules.live.get().0 != gen {
                        // Вызов висит без ответа, а параметры уже сменились —
                        // кадр впереди очереди СТАРОМУ ребёнку не отдаём: иначе
                        // понижение потолка записи (или любая другая смена)
                        // обходится долгим вызовом, который держит канал занятым,
                        // пока новые вызовы продолжают уходить ребёнку с прежними,
                        // более широкими правами (находка проверки безопасности,
                        // круг исправления 2 задачи 3). Ждём тишины ограниченный
                        // срок, не трогая очередь, кроме как дочитывая в неё агента.
                        match wait_for_quiet(&mut sr, &mut buf, &mut f, &mut pending_frames, &in_flight, GEN_SWITCH_QUIET_TIMEOUT).await {
                            Quiet::AgentEof => break EpochEnd::AgentEof,
                            outcome => {
                                // Выключение проверяется первым для обоих
                                // оставшихся исходов — тишина или истёкший срок:
                                // пока MCP выключены, ни то ни другое не повод
                                // поднимать ребёнка на новых параметрах, которому
                                // тут же откажут. Кадр не трогаем: `handle_request`
                                // в ветке `Dormant` ниже сама ответит ему честным
                                // отказом без ребёнка, свой текст здесь не нужен
                                // (находка проверки безопасности, круг исправления
                                // 3, находка 2 — эта ветка её не звала вовсе).
                                if mcp_is_off(&rules.enabled) {
                                    break EpochEnd::Dormant;
                                }
                                if outcome == Quiet::TimedOut {
                                    // Висевший вызов так и не отпустил канал —
                                    // кадру, что ждал своей очереди, отвечаем
                                    // честным отказом сами (не ребёнку —
                                    // `degraded_reply` уже умеет этот текст) и
                                    // рестартуем всё равно: иначе один вечный
                                    // вызов запер бы канал навсегда.
                                    let fr = pending_frames.pop_front().unwrap();
                                    if let Frame::Line(l) = &fr {
                                        if let Some(reply) = degraded_reply(
                                            l,
                                            rules.inject,
                                            &not_running(who, "параметры сменились, а предыдущий вызов не завершился вовремя"),
                                        ) {
                                            let _ = out_tx.send(reply).await;
                                        }
                                    }
                                }
                                let (now_gen, now_cfg) = rules.live.get();
                                gen = now_gen;
                                cfg = now_cfg;
                                break EpochEnd::Restart;
                            }
                        }
                    }
                }
                let fr = pending_frames.pop_front().unwrap();
                if handle_request(fr, &rules, &out_tx, &pending, &running, Some(&mut stdin), &log, &mcp_off_warned, &in_flight, &handshake)
                    .await
                    .is_err()
                {
                    break EpochEnd::WriteFailed;
                }
                continue;
            }
            tokio::select! {
                n = sr.read(&mut buf) => {
                    match n {
                        Ok(0) | Err(_) => break EpochEnd::AgentEof,
                        Ok(n) => pending_frames.extend(f.push(&buf[..n])),
                    }
                }
                status = child.wait() => break EpochEnd::ChildExited(status),
                // Ушёл тот, кто запустил процесс (`orphan::guard`): для этого
                // соединения это то же самое, что ушедший агент, — и уборка
                // нужна та же, с `grace_kill` и `drop(job)`. Своего конца
                // перечисление не просит: EOF от агента мы в этом случае и
                // не дождались (замер 31.10), а итог один.
                () = crate::orphan::launcher_gone() => break EpochEnd::AgentEof,
            }
        };

        // Канал закрылся (или рестарт), а ребёнок не вышел сам: несколько
        // секунд на выход, затем принудительно — иначе `oscript.exe` с
        // Конфигуратором под ним живут до перезапуска, а следующий вызов
        // видит «закройте Конфигуратор».
        let grace_kill = |mut stdin: tokio::process::ChildStdin, mut child: tokio::process::Child| async move {
            let _ = stdin.shutdown().await;
            match tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await {
                Ok(s) => s,
                Err(_) => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            }
        };
        match end {
            EpochEnd::ChildExited(status) => {
                let _ = from_child.await;
                let tail = err_tail.await.unwrap_or_default();
                drop(job);
                break (status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1), false, tail);
            }
            EpochEnd::AgentEof | EpochEnd::WriteFailed => {
                // Уходит агент — уводим и ребёнка. Это наша уборка, и
                // помечаем её как свою: иначе снятый нами процесс выглядит
                // в журнале поломкой.
                let status = grace_kill(stdin, child).await;
                let _ = from_child.await;
                let tail = err_tail.await.unwrap_or_default();
                drop(job);
                break (status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1), true, tail);
            }
            EpochEnd::Restart => {
                let _ = grace_kill(stdin, child).await;
                // Задание снимается ДО ожиданий чтения, не после: внук,
                // держащий те же трубы вывода (`oscript.exe` → `1cv8.exe`),
                // иначе не выпустил бы `from_child`/`err_tail` из ожидания
                // никогда — прямого ребёнка `grace_kill` уже снял, а внука
                // способно снять только закрытие задания (Windows:
                // `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, `job::Job::drop`).
                // Находка проверки безопасности, круг исправления 3 —
                // дефект старше этой правки (тот же порядок был и раньше),
                // чинится одной перестановкой на этом же пути.
                drop(job);
                let _ = from_child.await;
                // `in_flight` — счётчик на СОЕДИНЕНИЕ (заводится один раз
                // вне цикла эпох), не на ребёнка: если этот рестарт
                // форсирован истечением срока ожидания тишины (`TimedOut`),
                // висевший вызов так и не получил ответа, и без сброса
                // счётчик остался бы ненулевым навсегда — гейтя проверку
                // тишины следующей эпохи до бесконечности (круг исправления
                // 3, находка 1). Сброс — ПОСЛЕ `from_child.await`, не раньше:
                // если старый ребёнок успел ответить в последний момент,
                // его собственный `dec_in_flight` должен успеть сработать
                // первым, не наступать ему на пятки гонкой.
                in_flight.store(0, Ordering::Relaxed);
                let _ = err_tail.await;
                log(Event::Say(format!("{who}: параметры базы сменились, следующий вызов идёт в {}", cfg.current().base_path)));
                continue;
            }
            EpochEnd::Dormant => {
                let _ = grace_kill(stdin, child).await;
                let _ = from_child.await;
                // Тот же сброс и по той же причине, что у `Restart` выше —
                // спячка тоже заходит сюда из ветки `TimedOut`.
                in_flight.store(0, Ordering::Relaxed);
                let _ = err_tail.await;
                drop(job);
                log(Event::Say(format!("{who}: {SUBJECT} выключен — ребёнок освобождён, соединение остаётся")));
                // Без ребёнка, пока не включат снова: та же `handle_request`,
                // которой отвечается и живой ребёнок, со `stdin: None` —
                // второй механизм ответа без ребёнка заводить незачем,
                // отказ агенту несёт то же слово, что и при живом ребёнке
                // (`DISABLED_TEXT`/`disabled_text`/`licence::REFUSAL`).
                loop {
                    // ПОРЯДОК ЭТИХ ДВУХ ПРОВЕРОК НЕСУЩИЙ, не переставлять:
                    // выключение проверяется ПЕРВЫМ, даже если строка от
                    // агента уже легла в очередь. Включили снова — она ждёт
                    // СВЕЖЕГО ребёнка (ниже, выход из спячки), а не отказ
                    // без него. Поменяй строки местами — и включение,
                    // застигшее мост с непустой `pending_frames` (самый
                    // частый случай: тот же вызов, на который перед этим
                    // ответили отказом, присылают снова), отвечало бы ЕЙ ЖЕ
                    // спячкой ещё раз, вместо того чтобы дойти до свежего
                    // ребёнка. Красный на перестановке —
                    // `disabling_mcp_mid_connection_releases_the_child_and_enabling_replays_the_handshake`
                    // ниже (он и ловил эту самую перестановку в круге
                    // исправления).
                    if !mcp_is_off(&rules.enabled) {
                        break;
                    }
                    if !pending_frames.is_empty() {
                        let fr = pending_frames.pop_front().unwrap();
                        let _ =
                            handle_request(fr, &rules, &out_tx, &pending, &running, None, &log, &mcp_off_warned, &in_flight, &handshake)
                                .await;
                        continue;
                    }
                    tokio::select! {
                        n = sr.read(&mut buf) => match n {
                            Ok(0) | Err(_) => break 'connection (-1, true, format!("агент отключился, пока {SUBJECT} был выключен")),
                            Ok(n) => pending_frames.extend(f.push(&buf[..n])),
                        },
                        () = crate::orphan::launcher_gone() => break 'connection (-1, true, format!("агент отключился, пока {SUBJECT} был выключен")),
                        _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                    }
                }
                // Включили снова: свежие параметры на спавн нового ребёнка —
                // не те, что были до спячки (та же причина, что у `Restart`).
                let (now_gen, now_cfg) = rules.live.get();
                gen = now_gen;
                cfg = now_cfg;
                log(Event::Say(format!("{who}: {SUBJECT} включён — поднимаю ребёнка в {}", cfg.current().base_path)));
                continue;
            }
        }
    };

    // Ребёнок ушёл, не ответив на tools/list. Наши инструменты агент получает
    // всё равно — но только у моста, который их вообще подмешивает; у 777N
    // своих нет, и прежде этот `tools/list` не получал ОТВЕТА ВООБЩЕ. Молчать
    // здесь нельзя по тому же закону, по которому нельзя отдавать пустой
    // список (см. `degraded_reply`): агент ждёт ответа, а дождался бы разрыва
    // соединения без слов. Теперь — ошибка с причиной, той же формулировкой.
    let unanswered: Vec<Value> = pending.lock().unwrap().drain().map(|(_, (id, _))| id).collect();
    for id in unanswered {
        let reply = if rules.inject {
            jsonrpc::list_reply(&id, jsonrpc::our_tools())
        } else {
            jsonrpc::error_reply(&id, SERVER_ERROR, &not_running(who, "процесс закончился, не ответив на список инструментов"))
        };
        let _ = out_tx.send(reply).await;
    }
    // Свои задачи дорабатывают: их ответы ещё могут дойти до агента.
    let ours: Vec<_> = running.lock().unwrap().drain().map(|(_, h)| h).collect();
    for h in ours {
        let _ = h.await;
    }
    drop(out_tx);
    let _ = writer.await;
    on_exit(code, by_us, common::proc::redact_text(&tail));
}

/// Одна строка от агента: кому она. `Err` — ребёнок закрыл stdin.
///
/// Десять доводов — нарочно: это десять разных одолженных соседей одного
/// вызова (`&mut stdin` среди них), и у функции единственный вызывающий.
/// Собрать их в структуру значит завести тип с временем жизни и `&mut`
/// внутри — читателю от этого не легче, а место ошибки прибавится.
///
/// `stdin` — `None`, когда ребёнка нет вовсе: мост в спячке
/// (`EpochEnd::Dormant`), MCP выключены и ребёнок отпущен. Вызывающий тот же
/// самый (единственный, по-прежнему) — второй функции-двойника для «без
/// ребёнка» не завели: каждая ветка ниже, которой нужен ребёнок, при `None`
/// отвечает агенту тем же отказом, каким отвечает сегодня при включённом
/// переключателе, а не распадается по-своему.
#[allow(clippy::too_many_arguments)]
async fn handle_request(
    fr: Frame,
    rules: &Arc<Rules>,
    out: &mpsc::Sender<Vec<u8>>,
    pending: &Pending,
    running: &Running,
    stdin: Option<&mut tokio::process::ChildStdin>,
    log: &Sink,
    mcp_off_warned: &AtomicBool,
    in_flight: &AtomicU64,
    handshake: &HandshakeCell,
) -> Result<(), ()> {
    // A line over the Framer's cap is never passed on, on either port: a
    // line the bridge did not buffer whole is not one it can gate or route.
    // The agent hears why (a parse error with id null) instead of silence.
    let line = match fr {
        Frame::Raw(b) => {
            if b.ends_with(b"\n") {
                let _ = out.send(jsonrpc::error_reply(&Value::Null, -32700, "мост 1c-connect: строка длиннее 8 МиБ отброшена")).await;
            }
            return Ok(());
        }
        Frame::Line(l) => l,
    };
    // Ни на одном порту, ни при каком переключателе: ответить такому вызову
    // нечем (нет id), а пропустить его — значит исполнить побочный эффект
    // (например, cf_load) без единого следа в ответах агенту. Решение
    // заказчика: отбой всегда, вместо того чтобы один раз обойти проверку.
    if jsonrpc::is_tools_call_without_id(&line) {
        log(Event::Warn("вызов инструмента без идентификатора отброшен".into()));
        return Ok(());
    }
    // Несёт ли исходная строка верхнеключевой `id`: если дойдёт до ребёнка,
    // тот обязан ответить на неё ровно один раз — на этом считает
    // `in_flight` (см. заголовок `pipe_jsonrpc`), чтобы смена параметров не
    // ударила по вызову, который уже в работе.
    let reply_expected = expects_reply(&line);
    // Рукопожатие этого соединения — на всякий случай, независимо от
    // переключателя и порта: `initialize`/`notifications/initialized` и так
    // идут как обычно (см. ветки ниже), запоминается только их факт.
    capture_handshake(&line, handshake);
    // Истёкший срок заглушки лицензии запирает вызовы тем же путём, что
    // снятый переключатель (спека, п. 9): не своей веткой на каждый отказ, а
    // тем же `off` — иначе пришлось бы продублировать все ветки ниже, и
    // какая-нибудь из них однажды разошлась бы с остальными. Меняется только
    // текст отказа: человек должен прочитать причину, а не «включите
    // переключатель», которого не хватит.
    let expired = matches!(crate::licence::state_now(), crate::licence::State::Expired);
    let off = expired || !rules.enabled.load(Ordering::Relaxed);
    // Текст считаем только когда он нужен: на включённом обслуживании каждый
    // кадр брал мьютекс замка и выделял строку, которую никто не читает.
    let refusal_text = || if expired { crate::licence::REFUSAL.to_string() } else { disabled_text(off_reason().as_deref()) };
    if !rules.inject {
        // 777N (mcp-1c) не ведёт разбор JSON-RPC вовсе — голый проброс, как
        // раньше у pipe_process. Включён — байт в байт, что угодно; выключен
        // — закрыто по умолчанию: вперёд уходит только то, что уверенно
        // опознано безопасным (см. `jsonrpc::mcp_gate_while_off`), иначе
        // непонятая строка стала бы лазейкой в обход переключателя.
        if !off {
            // Посчитан ДО `raw = line` ниже (`line` в неё переезжает) — нужен
            // только недостижимой на практике ветке `None` чуть дальше.
            let id_if_none_reaches_here = request_id(&line);
            let mut raw = line;
            raw.push(b'\n');
            return match stdin {
                Some(s) => forward_counted(s, &raw, in_flight, reply_expected).await,
                // Недостижимо на практике: включённый мост без ребёнка не
                // бывает (спячка держит `off` истинным всё время, пока
                // ребёнка нет, см. `pipe_jsonrpc`). Но если это
                // предположение однажды подведёт — отвечаем тем же отказом,
                // что и соседние ветки без ребёнка (ревью круга исправления:
                // здесь раньше стоял `Err(())`, который не посылал агенту
                // ничего, хотя сосед обещал словами честный отказ).
                None => {
                    if reply_expected {
                        if let Some(id) = id_if_none_reaches_here {
                            let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                        }
                    }
                    Ok(())
                }
            };
        }
        return match jsonrpc::mcp_gate_while_off(&line) {
            jsonrpc::McpOffGate::Forward => match stdin {
                Some(s) => {
                    let mut raw = line;
                    raw.push(b'\n');
                    forward_counted(s, &raw, in_flight, reply_expected).await
                }
                // Ребёнка нет (спячка): рукопожатие и прочие признанные
                // методы отвечаются тем же отказом, что и `tools/call`, —
                // уведомление (нет `id`) отвечать нечем, молча мимо.
                None => {
                    if reply_expected {
                        if let Some(id) = request_id(&line) {
                            let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                        }
                    }
                    Ok(())
                }
            },
            jsonrpc::McpOffGate::Refuse(id) => {
                let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                Ok(())
            }
            jsonrpc::McpOffGate::ParseError(id) => {
                let _ = out.send(jsonrpc::error_reply(&id, -32700, "мост 1c-connect: строка не распознана, пока MCP выключены")).await;
                Ok(())
            }
            jsonrpc::McpOffGate::Drop => {
                // Пустая строка (голый \n от баннера или keepalive) — вообще
                // не повод для журнала; на не пустых — одна запись за всё
                // соединение, иначе шквал одинаковых строк залил бы журнал.
                if !line.is_empty() && !mcp_off_warned.swap(true, Ordering::Relaxed) {
                    log(Event::Warn(
                        "mcp-1c: нераспознанная строка от агента отброшена, пока MCP выключены (дальнейшие такие строки в журнал не пишутся)".into(),
                    ));
                }
                Ok(())
            }
        };
    }
    // 778N (vrunner-mcp): полный разбор — белый список, наши инструменты.
    // Свежий снимок параметров на этот самый вызов — не раньше (иначе
    // «Сохранить» между вызовами осталось бы незаметным) и не позже (иначе
    // один вызов мог бы собрать строку подключения из одной конфигурации, а
    // каталог проекта — из другой). Переключатель — тем же механизмом, что
    // обычный белый список: пустой список на время разбора строки проводит
    // любой tools/call через Route::Disabled/Route::OurCall, и обе ветки
    // ниже тут же отвечают отказом по переключателю вместо обычного текста.
    let (_, cfg) = rules.live.get();
    let empty: Vec<String> = Vec::new();
    let tools = cfg.current().tools.clone();
    // Потолок «только чтение» закрывает ровно то, что меняет ДАННЫЕ В БАЗЕ —
    // белый список `[host] tools` (`cf_load`, `infobase_delete`, сборка и
    // тесты конфигурации), точно как выключенные MCP: различать внутри
    // ЭТОГО списка безопасные инструменты от пишущих нечем, и свой список
    // для этого не заводим (он разошёлся бы с реальностью). Свои git-
    // инструменты (`project_status`/`pull`/`push`, `Route::OurCall` ниже) в
    // этот список не входят вовсе — они не про базу, а про исходники в git
    // (коммит, pull/push), и право «Запись данных» их не касается ни в одном
    // положении. Беспошлинными они от этого не стали: своё право у них своё,
    // и спрашивается оно у той же двери там же, где они и исполняются.
    //
    // **Право на вызов спрашивается у ДВЕРИ, и отвечает ей одна книга** (`door::may` → `access::can`). Спрашивается на этот самый
    // вызов, а не на соединение вперёд: `cfg` — свежий снимок (`rules.live.get()` выше), книга допуска перечитывается тем же
    // решением, и переключение права само подхватывается без рестарта моста, а отзыв действует немедленно.
    //
    // **Второй меры здесь больше нет.** Прежде право складывалось прямо тут из трёх слагаемых (`wire::folded_write`: потолок
    // машины, слово карточки, потолок той машины), и ровно это было дырой 11.11 (`f36f5cb`) — складывали в двух местах порознь.
    // Теперь слагаемых столько же, но место одно, и оно не здесь: выданное владельцем лежит в книге рёбер, объявление той стороны
    // приезжает доводом (`Rules::agreed`), пересечение считает `can`.
    //
    // Умение спрашивается одно — запись данных, — и это не упрощение: белый список `[host] tools` сегодня и есть «инструменты,
    // которые меняют данные в базе», различать внутри него нечем (довод у `allowed` ниже), а набором умений он становится задачей 4.
    let may_write = matches!(
        crate::door::may(&rules.kit, &cfg, &cfg.current().id(), &rules.asking, crate::access::Ability::WriteData),
        crate::access::Verdict::Yes
    );
    let allowed: &[String] = if off || !may_write { &empty } else { &tools };
    let defaults = connection_args(&cfg);
    match jsonrpc::route_request_with(&line, allowed, &defaults) {
        Route::Drop => Ok(()),
        Route::Reject { id, code, why } => {
            let _ = out.send(jsonrpc::error_reply(&id, code, &format!("мост 1c-connect: {why}"))).await;
            Ok(())
        }
        Route::ListRequest { id, line } => match stdin {
            Some(s) => {
                // Список для фильтрации ответа ребёнка — `allowed`, то есть
                // уже с учётом потолка «только чтение» на МОМЕНТ ЭТОГО
                // запроса (не `tools` целиком): иначе под `read_only`
                // ответ ребёнка фильтровался бы полным списком toml, и
                // `cf_load` вернулся бы в `tools/list`, хотя вызвать его
                // нельзя. Свои инструменты (`our_tools`) `rewrite_list_reply`
                // подмешивает на последней странице безусловно — право
                // «Запись данных» им не писано (см. довод у `allowed` выше), а
                // своё у них спрашивается на ВЫЗОВЕ (`Route::OurCall`): два
                // места, спрашивающих одно право, разошлись бы — список
                // показывал бы одно, а вызов отвечал другое.
                pending.lock().unwrap().insert(key(&id), (id, allowed.to_vec()));
                forward_counted(s, &line, in_flight, reply_expected).await
            }
            // Ребёнка нет (спячка) — список инструментов редактору отвечаем
            // своими: тем же приёмом, которым отвечается `tools/list`,
            // оставшийся без ответа на уходе ребёнка (конец этой функции,
            // `unanswered` ниже) — список в редакторе остаётся живым, как
            // того требует заголовок `ops_host::run_mcp`.
            None => {
                let _ = out.send(jsonrpc::list_reply(&id, jsonrpc::our_tools())).await;
                Ok(())
            }
        },
        Route::Disabled { id, tool } => {
            // Три разные причины — три разных текста: человек чинит не одно
            // и то же в ответ на выключенные MCP, на потолок записи и на
            // обычный белый список `[host] tools`.
            let text = if off {
                refusal_text()
            } else if !may_write {
                VRUNNER_CEILING_TEXT.to_string()
            } else {
                format!("инструмент {tool} выключен в 1c-connect.toml (поле tools соединения)")
            };
            let _ = out.send(jsonrpc::text_reply(&id, &text, true)).await;
            Ok(())
        }
        Route::PlatformCall { id, tool, line } => {
            let n = (rules.configurator_running)();
            if n > 0 {
                let _ = out
                    .send(jsonrpc::text_reply(
                        &id,
                        &format!("{tool}: на машине запущен 1cv8.exe ({n}) — закройте Конфигуратор и клиентов 1С, затем повторите"),
                        true,
                    ))
                    .await;
                Ok(())
            } else {
                match stdin {
                    Some(s) => forward_counted(s, &line, in_flight, reply_expected).await,
                    // Недостижимо при включённых MCP наяву (см. `off`
                    // выше — пустой список допущенных гонит любой tools/call
                    // в `Disabled` раньше, чем дело дойдёт до платформенного
                    // инструмента); отказ честнее тишины, если это всё же
                    // не так.
                    None => {
                        let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                        Ok(())
                    }
                }
            }
        }
        Route::OurCall { id, tool, args } => {
            if off {
                let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                return Ok(());
            }
            // **Обмен файлами проекта — ПРАВО, и спрашивают его у той же
            // двери** (замысел, раздел 13: «Обмен файлами проекта» стоит в
            // списке прав доступа рядом с чтением и записью данных). Прежде
            // эта дорога двери не спрашивала вовсе, и под старой моделью это
            // было задумано так: право «Запись данных» её инструментов не
            // касается ни в одном положении — они коммитят и передают ветку в
            // git, то есть исходники, а не данные в самой базе 1С (`cf_load`
            // их туда переносит, и вот ЕГО закрывает `allowed` выше). Эта
            // граница осталась где была.
            //
            // Но граница права — не единственный вопрос двери. «Доступа нет»
            // и «доступ приостановлен» говорят не о том, что спрашивающему
            // можно, а о том, допущен ли он ВООБЩЕ: приостановленная сторона
            // не вправе получить ни базу, ни каталог проекта, и дорога
            // git-инструментов тут не исключение (находка ревью задачи 2б).
            //
            // Спрашивается это ТОЛЬКО о стороне: хозяину машины каталог на его
            // диске не выдавал никто, и спрашивать о нём не у кого (решение
            // владельца, круг 3; довод целиком у `door::may_project_files`).
            // Выключатель MCP выше это не отменяет — он про процесс, а не про
            // право, и закрывает дорогу всем.
            //
            // Три причины — три текста, тем же правилом, что у
            // `Route::Disabled` выше: человек чинит не одно и то же.
            let refusal = match crate::door::may_project_files(&rules.kit, &cfg, &cfg.current().id(), &rules.asking) {
                crate::access::Verdict::Yes => None,
                crate::access::Verdict::NoAccess => Some(NO_ACCESS_TEXT),
                crate::access::Verdict::Paused => Some(PAUSED_TEXT),
                crate::access::Verdict::NotAllowed(what) => {
                    // Умение в отказе — то самое, о котором спросили: `access::in_set` отвечает именем вопроса, а вопрос здесь
                    // один. Своего словаря умений в мосте поэтому нет — он был бы вторым носителем того же имени.
                    debug_assert_eq!(what, crate::access::Ability::ProjectFiles, "дверь ответила не про то умение, о котором спросили");
                    Some(PROJECT_FILES_TEXT)
                }
            };
            if let Some(text) = refusal {
                let _ = out.send(jsonrpc::text_reply(&id, text, true)).await;
                return Ok(());
            }
            // Свежий `Project` из того же снимка `cfg`, что и выше — не из
            // ячейки, замороженной при подключении: каталог и ветка идут за
            // «Сохранить», как и строка подключения.
            let project = Arc::new(crate::project::Project::from_cfg(&cfg, &rules.tools_dir));
            let out = out.clone();
            let k = key(&id);
            let h = tokio::spawn(async move {
                let (text, is_error) = tokio::task::spawn_blocking(move || crate::project::call(&project, &tool, &args))
                    .await
                    .unwrap_or_else(|e| (format!("сорвалось: {e}"), true));
                let _ = out.send(jsonrpc::text_reply(&id, &text, is_error)).await;
            });
            // Kept for the life of the connection, finished or not: a cancel
            // for an id the bridge answered must never reach the child.
            running.lock().unwrap().insert(k, h);
            Ok(())
        }
        // ponytail: abort drops the waiter; the blocking git call itself runs
        // to its end and frees the project mutex then. Enough for a pilot.
        Route::Cancel { id, line } => {
            let ours = {
                let map = running.lock().unwrap();
                map.get(&key(&id)).map(|h| h.abort()).is_some()
            };
            if ours {
                Ok(())
            } else {
                match stdin {
                    Some(s) => forward_counted(s, &line, in_flight, reply_expected).await,
                    // Ребёнка нет (спячка) — отменять уже нечего, а отмена —
                    // уведомление, ответа не ждёт.
                    None => Ok(()),
                }
            }
        }
        Route::Forward(line) => match stdin {
            Some(s) => forward_counted(s, &line, in_flight, reply_expected).await,
            // Ребёнок нет (спячка): протокольные методы вроде `ping` или
            // повторного `initialize` отвечаются тем же отказом, что и
            // вызов инструмента, — уведомление отвечать нечем.
            None => {
                if reply_expected {
                    if let Some(id) = request_id(&line) {
                        let _ = out.send(jsonrpc::text_reply(&id, &refusal_text(), true)).await;
                    }
                }
                Ok(())
            }
        },
    }
}

/// Канонический текст уже с `\n` на конце.
async fn forward(stdin: &mut tokio::process::ChildStdin, line: &[u8]) -> Result<(), ()> {
    stdin.write_all(line).await.map_err(|_| ())
}

/// Как `forward`, но считает «отправлено ребёнку — ждёт ответа» (см.
/// `in_flight` в `pipe_jsonrpc`): пока счётчик не ноль, менять ребёнка под
/// разговором нельзя, только когда он сам опустеет на следующем запросе.
async fn forward_counted(
    stdin: &mut tokio::process::ChildStdin,
    line: &[u8],
    in_flight: &AtomicU64,
    reply_expected: bool,
) -> Result<(), ()> {
    if reply_expected {
        in_flight.fetch_add(1, Ordering::Relaxed);
    }
    forward(stdin, line).await
}

/// Несёт ли строка от агента верхнеключевой `id` — грубая проверка (не
/// через `key_ci`, как `route_request_with`): для подсчёта висящих вызовов
/// точность разбора не нужна, а дубль ключа здесь не повод отказывать.
fn expects_reply(line: &[u8]) -> bool {
    serde_json::from_slice::<Value>(line).ok().and_then(|v| v.as_object().map(|o| o.contains_key("id"))).unwrap_or(false)
}

/// Снять со счётчика висящих вызовов без риска уйти в минус: ответ, пришедший
/// без пары (ребёнок и сам может прислать лишнее), не должен навечно
/// заблокировать рестарт.
fn dec_in_flight(in_flight: &AtomicU64) {
    let _ = in_flight.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_sub(1)));
}

/// Метод строки от агента, если это JSON-объект с понятным `method`: грубое
/// распознавание `initialize`/`notifications/initialized` для рукопожатия
/// (см. `Handshake`), без претензии на строгость `route_request_with`.
fn method_of(line: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(line).ok()?.get("method")?.as_str().map(str::to_string)
}

/// `id` строки, если он есть — чтобы ответить прямым отказом вызову, которому
/// не удалось передать рукопожатие (см. `replay_handshake`).
fn request_id(line: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(line).ok()?.get("id").cloned()
}

/// Запомнить рукопожатие, если эта строка — `initialize` или
/// `notifications/initialized`; остальное не трогает. Общая часть для
/// обычной обработки (`handle_request`) и режима без ребёнка (см.
/// `degraded_reply`) — там, где это работает заранее, прежде чем ребёнок
/// вообще поднимется.
fn capture_handshake(line: &[u8], handshake: &HandshakeCell) {
    let Some(m) = method_of(line) else { return };
    if m.eq_ignore_ascii_case("initialize") {
        let mut raw = line.to_vec();
        raw.push(b'\n');
        handshake.lock().unwrap().initialize = Some(raw);
    } else if m.eq_ignore_ascii_case("notifications/initialized") {
        let mut raw = line.to_vec();
        raw.push(b'\n');
        handshake.lock().unwrap().initialized = Some(raw);
    }
}

/// Код JSON-RPC «ошибка на нашей стороне» (`-32603`, internal error) — им
/// отвечается `tools/list`, когда списка нет вовсе: агент обязан прочитать
/// ОТКАЗ, а не успешный ответ с нулём инструментов.
const SERVER_ERROR: i64 = -32603;

/// Слова отказа «мост есть, ребёнка нет» — одни на `tools/list` и на
/// `tools/call`: читатель чинит одно и то же, и две формулировки одной
/// причины расходились бы молча.
fn not_running(who: &str, why: &str) -> String {
    format!("мост 1c-connect: {who} не запускается ({why}) — исправьте и повторите")
}

/// Пока ребёнка нет (запуск не удался) — читаемый ответ вместо тишины или
/// разрыва соединения: иначе Zed решит, что сервер упал, и человеку придётся
/// руками поднимать оба порта заново. `initialize` отвечает так, будто сервер
/// жив, `tools/call` и всё прочее именованное с `id` — явным отказом с
/// причиной; уведомление (нет `id`) — отвечать нечем, и это не повод для
/// записи в журнал.
///
/// **`tools/list` отвечает СПИСКОМ только там, где список непуст** (починка
/// 25.11). У 778N это свои инструменты — их и спрашивать не у кого, они есть
/// всегда. У 777N своих нет, и прежде здесь отдавался пустой список: ответ
/// по форме успешный, а по смыслу — тишина в его одежде. Человек читал
/// `1c: connected, 0 tools` и заключал, что продукт не умеет ничего, тогда
/// как причина была названа — только некому (замер живого агента `pi` 25.11).
/// Пустой список инструментов этой функцией больше невыразим: нет своих —
/// значит ошибка JSON-RPC с причиной, и её агент покажет человеку.
fn degraded_reply(line: &[u8], inject: bool, said: &str) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_slice(line).ok()?;
    let method = v.get("method")?.as_str()?.to_string();
    let id = v.get("id").cloned();
    if method.eq_ignore_ascii_case("initialize") {
        let id = id?;
        let reply = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "1c-connect", "version": "0"}},
        });
        let mut out = serde_json::to_vec(&reply).unwrap();
        out.push(b'\n');
        Some(out)
    } else if method.eq_ignore_ascii_case("tools/list") {
        let id = id?;
        Some(if inject { jsonrpc::list_reply(&id, jsonrpc::our_tools()) } else { jsonrpc::error_reply(&id, SERVER_ERROR, said) })
    } else {
        let id = id?;
        Some(jsonrpc::text_reply(&id, said, true))
    }
}

/// Сколько ждать тишины (`in_flight == 0`) после смены параметров, пока
/// под разговором висит вызов без ответа, прежде чем форсировать рестарт.
/// Без предела один вечный (или просто очень долгий — `cf_decompile` на
/// крупной конфигурации) вызов держал бы канал занятым навсегда, и ни один
/// новый вызов не добрался бы до параметров, на которых его ждёт собранная
/// заново команда — находка проверки безопасности (круг исправления 2
/// задачи 3 плана «тонкий срез ценности»): понижение потолка записи можно
/// было обойти именно так — держать вызов открытым и слать новые поверх
/// него тому же, более широкому по правам ребёнку.
///
/// ponytail: разумный срок, не измеренный на настоящем `cf_decompile` —
/// поднять константу, если редкое совпадение долгой операции со сменой
/// параметров начнёт рубить легитимные долгие вызовы заметно чаще, чем
/// редкое совпадение по времени и оправдывает.
const GEN_SWITCH_QUIET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Итог ожидания тишины (`wait_for_quiet`) после смены параметров, когда
/// под разговором всё ещё висит вызов без ответа.
#[derive(Debug, PartialEq, Eq)]
enum Quiet {
    /// Висевший вызов получил ответ (или был снят лишним `dec_in_flight`) —
    /// можно рестартовать как обычно.
    Reached,
    /// Агент отключился, пока мы ждали тишины.
    AgentEof,
    /// Срок истёк, а вызов всё ещё висит.
    TimedOut,
}

/// Ждёт, пока `in_flight` не станет нулём, НЕ трогая сам кадр, из-за
/// которого её позвали (он остаётся первым в `pending_frames` — решает,
/// что с ним делать, уже вызывающий, по итогу), но продолжая читать агента
/// в ту же очередь, чтобы не задержать его поток на время ожидания: кадры,
/// пришедшие в этом окне, просто копятся, как и всегда при занятом канале.
/// Опрос тиком, не уведомлением — единственный долгий вызов на соединении
/// — редкий путь, заводить под него `Notify`/condvar незачем.
async fn wait_for_quiet<R>(
    sr: &mut R,
    buf: &mut [u8],
    f: &mut Framer,
    pending_frames: &mut std::collections::VecDeque<Frame>,
    in_flight: &AtomicU64,
    timeout: std::time::Duration,
) -> Quiet
where
    R: AsyncRead + Unpin,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if in_flight.load(Ordering::Relaxed) == 0 {
            return Quiet::Reached;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Quiet::TimedOut;
        }
        tokio::select! {
            n = sr.read(buf) => match n {
                Ok(0) | Err(_) => return Quiet::AgentEof,
                Ok(n) => pending_frames.extend(f.push(&buf[..n])),
            },
            _ = tokio::time::sleep(remaining.min(std::time::Duration::from_millis(50))) => {}
        }
    }
}

/// Ждёт следующую строку от агента (из уже вынутых `pending_frames` или
/// читая поток заново) и отвечает ей отказом `degraded_reply` с данным
/// текстом причины — общий путь для двух бед с одним лечением (круг
/// исправления 2, пункт 1): ребёнка поднять не вышло, будь то отказ стража
/// раньше `spawn()` (чужой владелец локального порта) или сам `spawn()`,
/// упавший (бинарь/каталог не нашлись). `Ok(())` — отказ отправлен или
/// рукопожатие перехвачено, `Err(())` — агент отключился, и соединение пора
/// закрывать.
// Все десять — состояние одного соединения, которое нечем сгруппировать
// без того, чтобы собирать структуру ради одного вызова.
#[allow(clippy::too_many_arguments)]
async fn wait_and_reply_degraded<R>(
    sr: &mut R,
    buf: &mut [u8],
    f: &mut Framer,
    pending_frames: &mut std::collections::VecDeque<Frame>,
    handshake: &HandshakeCell,
    inject: bool,
    who: &str,
    reason: &str,
    out_tx: &mpsc::Sender<Vec<u8>>,
) -> Result<(), ()>
where
    R: AsyncRead + Unpin,
{
    let said = not_running(who, reason);
    loop {
        if !pending_frames.is_empty() {
            let fr = pending_frames.pop_front().unwrap();
            if let Frame::Line(l) = &fr {
                capture_handshake(l, handshake);
                if let Some(reply) = degraded_reply(l, inject, &said) {
                    let _ = out_tx.send(reply).await;
                }
            }
            return Ok(());
        }
        tokio::select! {
            n = sr.read(buf) => match n {
                Ok(0) | Err(_) => return Err(()),
                Ok(n) => pending_frames.extend(f.push(&buf[..n])),
            }
        }
    }
}

/// Рукопожатие одного соединения: `initialize` и, если он пришёл, идущий
/// следом `notifications/initialized` — ровно то, что агент послал бы
/// заново сам, если бы Zed переподключался. Нужно пережить рестарт ребёнка
/// (см. `pipe_jsonrpc`): свежий процесс — обычный MCP-сервер и вправе
/// отказать первому же `tools/call`, если до него не было `initialize`.
#[derive(Default, Clone)]
struct Handshake {
    initialize: Option<Vec<u8>>,
    initialized: Option<Vec<u8>>,
}

type HandshakeCell = Arc<Mutex<Handshake>>;
/// id переигранных `initialize`, чей ответ агенту отправлять не нужно: свой
/// он уже получил от первого ребёнка, второй с тем же id сбил бы Zed с толку.
type Swallow = Arc<Mutex<std::collections::HashSet<String>>>;

const RESTART_REFUSAL_TEXT: &str = "мост 1c-connect: сервер перезапущен на новой базе — повторите вызов";

/// Переиграть рукопожатие свежему ребёнку. Отдельный вызов `forward`, а не
/// `forward_counted`: это не вызов агента, и в `in_flight` ему не место —
/// ответ на `initialize` ловится через `swallow`, а не через обычный учёт.
async fn replay_handshake(stdin: &mut tokio::process::ChildStdin, handshake: &Handshake, swallow: &Swallow) -> Result<(), ()> {
    if let Some(init) = &handshake.initialize {
        if let Some(id) = request_id(init) {
            swallow.lock().unwrap().insert(key(&id));
        }
        forward(stdin, init).await?;
    }
    if let Some(ready) = &handshake.initialized {
        forward(stdin, ready).await?;
    }
    Ok(())
}

/// Одна строка от ребёнка: ответ на tools/list переписывается, но только у
/// моста, который подмешивает свои инструменты; остальное как есть. Список
/// допущенных инструментов для фильтрации берётся не из текущих параметров
/// (к моменту ответа они могли уже смениться), а из того, что действовало
/// на момент самого запроса — он и лежит в `pending` рядом с `id`.
fn rewrite_reply(fr: Frame, inject: bool, pending: &Pending) -> Vec<u8> {
    match fr {
        Frame::Raw(b) => b,
        Frame::Line(mut l) => {
            let entry = jsonrpc::is_response_with_id(&l).and_then(|id| pending.lock().unwrap().remove(&key(&id)));
            if inject {
                if let Some((_, allowed)) = &entry {
                    if let Some((_, out)) = jsonrpc::rewrite_list_reply(&l, allowed) {
                        return out;
                    }
                }
            }
            l.push(b'\n');
            l
        }
    }
}

/// Текст лимита сеансов учебной (и не только) платформы — он же идёт агенту
/// как есть, но человек должен узнать об этом из журнала: забытый сеанс
/// «Предприятия» держит единственную лицензию файловой базы.
const SESSION_LIMIT_TEXT: &str = "превышено предельное количество подключений";

/// Если строка от ребёнка — ответ инструмента с текстом лимита сеансов,
/// пишет строку в журнал; иначе ничего не делает. Ответ агенту эта функция
/// не трогает и не меняет. Разбор как JSON — не бесплатный (ответы с
/// деревом метаданных бывают мегабайтами), поэтому сначала строка
/// проверяется на ASCII-метку `isError` в сырых байтах, и только если она
/// нашлась — строка парсится и там уже ищется сама фраза. Искать в сырых
/// байтах саму кириллическую фразу нельзя: ребёнок вправе экранировать
/// не-ASCII как `\uXXXX`, и тогда байты фразы не встретятся вовсе, а разбор
/// JSON их всё равно вернул бы (serde сам снимает экранирование) — именно
/// это и было найдено ревью. `isError` — ASCII и в обычных (неошибочных)
/// ответах, в т.ч. мегабайтных деревьях метаданных, не встречается.
fn warn_on_session_limit(fr: &Frame, log: &Sink) {
    let Frame::Line(l) = fr else { return };
    if !bytes_contain(l, b"isError") {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(l) else { return };
    let Some(text) = v.pointer("/result/content/0/text").and_then(Value::as_str) else { return };
    if !text.contains(SESSION_LIMIT_TEXT) {
        return;
    }
    // Текст платформы может нести строку подключения целиком (File=…;Usr=…;
    // Pwd=…) — в журнал она идёт без пароля, тем же способом, что и хвост
    // stderr дочернего процесса.
    let text = common::proc::redact_text(text);
    log(Event::Warn(format!("агент не вошёл в базу: {text}; если 1С открыта у вас — закройте её")));
}

/// Подстрока в сырых байтах — без разбора кодировки: фраза либо есть в
/// строке как есть, либо нет.
fn bytes_contain(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Короткое имя нужно только тестам: рабочий код пишет полный путь.
    use crate::cfg::Cfg;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

    /// Комплект для теста `mcp_command`: ни `Command::new`, ни `.args`/`.env`
    /// не трогают диск — каталог может не существовать вовсе.
    fn kit_for_test() -> common::kit::Kit {
        common::kit::Kit::at(std::env::temp_dir())
    }

    /// Тем же приёмом, что `--base`/`--user`: `mcp_command` просто собирает
    /// флаг по `cfg`, не заглядывая ни на диск, ни в сеть. Имя у ребёнка —
    /// `--profile` (расхождение с `Cfg::configuration()` объяснено в её
    /// докстроке). Пусто в `cfg.current().configuration` доходит как `auto`, не
    /// как пропущенный флаг.
    #[test]
    fn the_profile_reaches_the_child_as_a_flag() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().configuration = "buh_3_0".into();
        let c = mcp_command(&cfg, &kit_for_test());
        let args: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into()).collect();
        let i = args.iter().position(|a| a == "--profile").expect("--profile нет среди аргументов");
        assert_eq!(args[i + 1], "buh_3_0");

        cfg.current_mut().configuration = String::new();
        let c2 = mcp_command(&cfg, &kit_for_test());
        let args2: Vec<String> = c2.as_std().get_args().map(|a| a.to_string_lossy().into()).collect();
        let i2 = args2.iter().position(|a| a == "--profile").expect("--profile нет среди аргументов");
        assert_eq!(args2[i2 + 1], "auto", "пустое значение — это auto, а не пропущенный флаг");
    }

    /// Буквально из брифа задачи 3: оба новых флага и `--profile` рядом —
    /// все три доходят до ребёнка ключами, не переменными.
    #[test]
    fn the_child_gets_the_toolset_the_access_and_the_configuration() {
        let mut c = crate::cfg::filled_for_test();
        c.current_mut().profile = "business".into();
        // Потолок — поле МАШИНЫ (`Cfg::write`), не карточки: с 10.11 его ставит `with_access`.
        let c = c.with_access("read_only");
        let cmd = mcp_command(&c, &kit_for_test());
        let argv: Vec<String> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(argv.windows(2).any(|w| w == ["--toolset", "business"]), "{argv:?}");
        assert!(argv.windows(2).any(|w| w == ["--access", "read_only"]), "{argv:?}");
        assert!(argv.windows(2).any(|w| w[0] == "--profile"), "{argv:?}");
    }

    /// Пустые `toolset`/`write` доходят как резолвленные умолчания
    /// (`business`/`read_only`), не как пропущенные флаги — тот же приём,
    /// что у `--profile` в `the_profile_reaches_the_child_as_a_flag`.
    #[test]
    fn empty_toolset_and_write_reach_the_child_as_their_defaults() {
        let cfg = crate::cfg::filled_for_test();
        let c = mcp_command(&cfg, &kit_for_test());
        let argv: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(argv.windows(2).any(|w| w == ["--toolset", "business"]), "{argv:?}");
        assert!(argv.windows(2).any(|w| w == ["--access", "read_only"]), "{argv:?}");
    }

    /// Шаг 6 брифа: после смены потолка на уже работающем ребёнке
    /// пересборка несёт другой `--access` — именно этот факт даёт жить
    /// `rules.live`/`rebuild` (`Serve::dispatch`, `EpochEnd::Restart`) без
    /// всякого GUI.
    #[test]
    fn rebuilding_the_command_after_the_ceiling_changes_carries_the_new_access() {
        let c = crate::cfg::filled_for_test().with_access("read_only");
        let before = mcp_command(&c, &kit_for_test());
        let args_before: Vec<String> = before.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args_before.windows(2).any(|w| w == ["--access", "read_only"]), "{args_before:?}");

        let c = c.with_access("read_write");
        let after = mcp_command(&c, &kit_for_test());
        let args_after: Vec<String> = after.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args_after.windows(2).any(|w| w == ["--access", "read_write"]), "{args_after:?}");
    }

    #[test]
    fn the_db_password_never_appears_in_the_command_line() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().db_password = "секрет-базы".into();
        let c = mcp_command(&cfg, &kit_for_test());
        let args: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into()).collect();
        assert!(!args.iter().any(|a| a.contains("секрет-базы")), "{args:?}");
        assert!(!args.iter().any(|a| a == "--password"), "{args:?}");
        let envs: Vec<(String, String)> =
            c.as_std().get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().into(), v?.to_string_lossy().into()))).collect();
        assert!(envs.contains(&("MCP_1C_PASSWORD".into(), "секрет-базы".into())), "{envs:?}");
    }

    /// Задача 4 плана «тонкий срез ценности», шаг 0 (блокирующий): комплект
    /// переезжает на сборку форка (`v1.6.0-14-g02d0fee`), а у форка нет
    /// ключа `--quiet` — замер ведущего 2.11 прямым запуском `--help`
    /// (форк знает `--profile`/`--toolset`/`--access`, но не `--quiet`;
    /// upstream v1.23.0 — наоборот). Оставь `--quiet` в аргументах, и
    /// ребёнок умирает на старте с «flag provided but not defined: -quiet»
    /// — MCP не поднимается вовсе ни с одним из двух бинарей разом (у
    /// upstream умирает `--profile`). Снятие безопасно: ночная проба
    /// `probe-tools.py` поднимала форк без `--quiet` и `tools/list`
    /// разобрался, посторонних строк в stdout не было.
    #[test]
    fn mcp_command_carries_no_quiet_flag_the_fork_does_not_know() {
        let cfg = crate::cfg::filled_for_test();
        let c = mcp_command(&cfg, &kit_for_test());
        let args: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(!args.iter().any(|a| a == "--quiet"), "форк не знает --quiet, а комплект теперь несёт его сборку: {args:?}");
    }

    /// Барьер строже предыдущего теста, и не случайно: там проверялось
    /// «нет лишнего известного ключа», здесь — «ключей ровно столько,
    /// сколько названо, не больше и не меньше». Цена ошибки измерена
    /// именно сегодня (задача 4 плана «тонкий срез ценности»): после задач
    /// 2 и 3 коннектор отправлял ребёнку `--quiet`, которого форк не знает
    /// — и до снятия этого ключа ребёнок умирал на старте с «flag provided
    /// but not defined: -quiet», а у upstream-бинаря ровно так же умирал
    /// `--profile`. В обоих случаях MCP пропадал целиком, а сверку всего
    /// перечня со `--help` форка ведущий делал один раз руками, глазами —
    /// следующий, кто добавит или снимет ключ, этой сверки может не
    /// сделать и узнает о расхождении от живого бухгалтера.
    ///
    /// Поэтому здесь не «содержит» и не «не содержит такой-то ключ», а
    /// точное равенство множеств: добавление или снятие любого ключа
    /// красит тест, и автору придётся либо вписать новый ключ в список
    /// ниже (и ответить себе — знает ли его форк), либо объяснить, почему
    /// он пропал.
    ///
    /// Полный перечень ключей форка (замер 2.11 прямым запуском `--help`
    /// на `D:\1c\projects\mcp-1c\bin\mcp-1c.exe`, `v1.6.0-14-g02d0fee`):
    /// `-access -base -cache-dir -db-password -db-user -debug -dump
    /// -install -install-profile -listen -password -platform
    /// -platform-version -profile -reindex -server -toolset -transport
    /// -user -version`. Коннектор передаёт подмножество: `--base --user
    /// --profile --toolset --access` всегда, `--dump` — только когда у
    /// `Cfg` свой каталог выгрузки (`dump_override`), поэтому сравниваются
    /// два случая отдельно, а не одно множество на оба.
    #[test]
    fn mcp_command_carries_exactly_the_flags_the_fork_knows_no_more_no_less() {
        fn flag_names(c: &tokio::process::Command) -> std::collections::BTreeSet<String> {
            let args: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert_eq!(args.len() % 2, 0, "ожидались только пары «ключ значение»: {args:?}");
            args.iter().step_by(2).cloned().collect()
        }
        let expected_without_dump: std::collections::BTreeSet<String> =
            ["--base", "--user", "--profile", "--toolset", "--access"].into_iter().map(String::from).collect();

        let mut cfg = crate::cfg::filled_for_test();
        assert!(cfg.dump_override().is_none(), "этот случай проверяет набор без --dump");
        let c = mcp_command(&cfg, &kit_for_test());
        assert_eq!(flag_names(&c), expected_without_dump, "без своего каталога выгрузки");

        cfg.current_mut().dump = "C:\\own\\dump".into();
        assert!(cfg.dump_override().is_some(), "этот случай проверяет набор с --dump");
        let mut expected_with_dump = expected_without_dump.clone();
        expected_with_dump.insert("--dump".into());
        let c2 = mcp_command(&cfg, &kit_for_test());
        assert_eq!(flag_names(&c2), expected_with_dump, "со своим каталогом выгрузки");
    }

    /// Круг исправления 2, пункт 1 (находка автоматической проверки
    /// безопасности): главная дорога, несущая пароль базы — `MCP_1C_PASSWORD`
    /// переменной окружения, — обязана идти через `mcp_command_guarded`, а
    /// не прямиком через `mcp_command`. Отказал страж — `Err`, и никакая
    /// команда не собрана: `pipe_jsonrpc` не получает что спавнить, ни один
    /// настоящий процесс пароля не увидит.
    ///
    /// Что здесь держит ТЕСТ, а что компилятор (находка 11 ревью круга 3 —
    /// прежняя докстрока выдавала второе за первое). Тест проверяет ровно
    /// одно: на отказе стража `mcp_command_guarded` возвращает `Err`, а не
    /// `Ok` с готовой командой. То, что в `Err` «физически нет `Command`», —
    /// свойство типа `Result<Command, String>`, его держит компилятор, и
    /// никакой `assert` тут не нужен и невозможен.
    ///
    /// Каталог состояния подставлен (`ops_host::with_state_dir_for_test`):
    /// в нём нет pid-файла, и страж отказывает именно поэтому. Прежняя
    /// редакция опиралась на отказ `Paths::of` из-за отсутствия
    /// `bin/httpd.exe` — а та проверка стоит под `if cfg!(windows)`
    /// (находка 9 ревью круга 3: на Linux тест держался на другом отказе или
    /// не держался вовсе). Теперь причина одна на обеих платформах, и
    /// `#[cfg(windows)]` не нужен.
    #[test]
    fn mcp_command_guarded_refuses_before_any_command_with_the_password_is_born() {
        let dir = std::env::temp_dir().join(format!("dev1c-bridge-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Чужой слушатель на проверяемом порту — не просто пустой каталог
        // состояния (круг исправления, отмена решения 2.11): «никто не
        // слушает, pid-файла нет» теперь не отказ вовсе (публикация просто
        // не поднята), и тест должен доказывать отказ там, где он и правда
        // случается — личность неизвестного держателя подтвердить нечем.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().publication = "auto".into();
        cfg.current_mut().http_port = Some(port);
        cfg.current_mut().db_password = "секрет-базы".into();
        let guarded = crate::ops_host::with_state_dir_for_test(&dir, || mcp_command_guarded(&cfg, &kit_for_test()));
        assert!(guarded.is_err());
        drop(listener);
    }

    /// Вторая половина того же утверждения: отказ не молчит абстрактным
    /// кодом — он несёт причину стража дословно, ту же, что видит человек в
    /// `verify`/`Extension::state`.
    #[test]
    fn mcp_command_guarded_refusal_names_the_guards_reason() {
        let dir = std::env::temp_dir().join(format!("dev1c-bridge-guard-reason-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Чужой слушатель, не просто пустой каталог (см. довод в
        // `mcp_command_guarded_refuses_before_any_command_with_the_password_is_born`):
        // «pid-файла нет» одно, без занятого порта, теперь не отказ.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().publication = "auto".into();
        cfg.current_mut().http_port = Some(port);
        // Непустой пароль — этот тест про текст отказа (он называет пароль
        // только когда пароль есть, см. докстроку `refuse_unless_ours`).
        cfg.current_mut().db_password = "секрет-базы".into();
        let err = crate::ops_host::with_state_dir_for_test(&dir, || mcp_command_guarded(&cfg, &kit_for_test())).unwrap_err();
        assert!(err.contains("pid-файл") && err.contains("пароль базы не отправлен"), "{err}");
        drop(listener);
    }

    /// Круг исправления финального ревью, С3: `mcp_command` сам `Result` не
    /// возвращает и опечатку в `toolset`/`configuration` глушит `unwrap_or`
    /// (докстрока там называла это «уже проверенным значением» — неверно на
    /// пути окна, см. `last-round-report.md`). Отказывать обязана именно эта
    /// обёртка — она и так стоит перед КАЖДЫМ живым вызывающим (`session.rs`),
    /// независимо от того, как непроверенный `Cfg` до неё добрался
    /// (`load_unchecked` → `adopt_cfg` → живая ячейка, путей несколько).
    /// `filled_for_test()` сам `validate()` не зовёт — это и есть
    /// непроверенный `Cfg`, тот самый вход.
    #[test]
    fn mcp_command_guarded_refuses_a_bad_toolset_before_the_guard_or_the_password() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().profile = "мусор".into();
        cfg.current_mut().db_password = "секрет-базы".into();
        let err = mcp_command_guarded(&cfg, &kit_for_test()).unwrap_err();
        assert!(err.contains("toolset") && err.contains("допустимые значения"), "{err}");
    }

    /// Тот же приём и тот же довод — для вида конфигурации.
    #[test]
    fn mcp_command_guarded_refuses_a_bad_configuration_before_the_guard_or_the_password() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().configuration = "мусор".into();
        cfg.current_mut().db_password = "секрет-базы".into();
        let err = mcp_command_guarded(&cfg, &kit_for_test()).unwrap_err();
        assert!(err.contains("configuration") && err.contains("допустимые значения"), "{err}");
    }

    /// Круг исправления, последний по `publication::guard_own_listener`:
    /// третий исход стража (`Guard::NotPublished` — порт свободен по прямой
    /// пробе, pid-файла нет) и здесь не строит команду. Ребёнку незачем
    /// стартовать с паролем к порту, на котором ничего нет — свой текст,
    /// другой, чем у обычного отказа стража (сосед
    /// `mcp_command_guarded_refusal_names_the_guards_reason`): причины
    /// разные, и человек чинит разное.
    #[test]
    fn mcp_command_guarded_refuses_without_building_a_command_when_publication_is_not_up() {
        let dir = std::env::temp_dir().join(format!("dev1c-bridge-guard-not-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Порт, на котором заведомо никто не слушает, — из тестового
        // диапазона (`ports::test_port`), а не отпущенный эфемерный: тот
        // успевал достаться соседнему тесту этого же бинарника, публикация
        // внезапно «отвечала», и падал не тот, кто виноват. pid-файла в
        // каталоге состояния нет и не было: ровно `NotPublished`.
        let port = crate::ports::test_port();
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().publication = "auto".into();
        cfg.current_mut().http_port = Some(port);
        // Пароль есть — доказывает, что отказ не от него и не от обычного
        // стража (тот назвал бы "pid-файл", этот — нет).
        cfg.current_mut().db_password = "секрет-базы".into();
        let err = crate::ops_host::with_state_dir_for_test(&dir, || mcp_command_guarded(&cfg, &kit_for_test())).unwrap_err();
        assert!(err.contains("не поднята"), "{err}");
        assert!(!err.contains("pid-файл"), "другая причина, другой текст, чем у обычного отказа стража: {err}");
    }

    /// Годные значения новую проверку не задевают: отказ всё равно приходит
    /// — но от стража (пустой каталог состояния, pid-файла нет), не от
    /// проверки `toolset`/`configuration`. Доказывает, что новая проверка не
    /// стала второй причиной отказа там, где человек ничего не напутал.
    #[test]
    fn mcp_command_guarded_lets_good_toolset_and_configuration_reach_the_guard() {
        let dir = std::env::temp_dir().join(format!("dev1c-bridge-guard-good-values-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Чужой слушатель, не просто пустой каталог — см. довод в
        // `mcp_command_guarded_refuses_before_any_command_with_the_password_is_born`.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().publication = "auto".into();
        cfg.current_mut().http_port = Some(port);
        cfg.current_mut().profile = "developer".into();
        cfg.current_mut().configuration = "generic".into();
        let err = crate::ops_host::with_state_dir_for_test(&dir, || mcp_command_guarded(&cfg, &kit_for_test())).unwrap_err();
        assert!(err.contains("pid-файл"), "{err}");
        drop(listener);
    }

    /// The test binary itself as the child: `__echo_child` below runs one of
    /// the scripted shapes picked by an env var — a portable fake mcp-1c/
    /// vrunner-mcp without a real build.
    fn child(env: (&str, &str)) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "bridge::tests::__echo_child", "--nocapture", "--quiet"]);
        c.env(env.0, env.1);
        c
    }

    #[test]
    fn __echo_child() {
        // Dies at once with a message on stderr — a portable "child never
        // got going" failure, for on_exit/redact_text coverage.
        if let Ok(msg) = std::env::var("BRIDGE_DIE") {
            eprintln!("{msg}");
            std::process::exit(3);
        }
        // A scripted MCP server: lists three tools, echoes the called tool's
        // name, prints a plain line on a cancel notification. NOISY: first
        // 200 KB of stderr, the way OneScript logs a long command.
        if std::env::var("BRIDGE_SCRIPT_NOISY").is_ok() {
            use std::io::Write;
            let line = "предупреждение OneScript, строка журнала номер N, ничего страшного\n".repeat(3000);
            std::io::stderr().write_all(line.as_bytes()).unwrap();
            std::io::stderr().flush().unwrap();
        }
        if std::env::var("BRIDGE_SCRIPT").is_ok()
            || std::env::var("BRIDGE_SCRIPT_NOISY").is_ok()
            || std::env::var("BRIDGE_SCRIPT_RECORD").is_ok()
            || std::env::var("BRIDGE_SCRIPT_HANG").is_ok()
        {
            use std::io::{BufRead, Write};
            let stdin = std::io::stdin();
            let mut out = std::io::stdout();
            // Доказательство того, НА КАКИХ параметрах этого ребёнка подняли:
            // `make_cmd` в тесте кладёт их в переменную окружения, ребёнок
            // печатает её значение один раз при старте, не дожидаясь строк —
            // без этого тест не отличил бы «тот же процесс ответил снова» от
            // «подняли нового на свежих параметрах».
            if let Ok(m) = std::env::var("BRIDGE_MARKER") {
                writeln!(out, "MARKER {m}").unwrap();
                out.flush().unwrap();
            }
            for line in stdin.lock().lines() {
                let line = line.unwrap();
                // A test wants proof of exactly what the child did or did not
                // read: a marker line reaches the agent as plain (non-JSON-RPC)
                // text, exactly like a banner from a real child would. Printed
                // for every line read, parseable or not — batches and junk
                // included — so a test can prove the bridge never forwarded them.
                if std::env::var("BRIDGE_SCRIPT_RECORD").is_ok() {
                    writeln!(out, "GOT {line}").unwrap();
                    out.flush().unwrap();
                }
                let v: serde_json::Value = match serde_json::from_str(&line) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let id = v["id"].clone();
                if v["method"].as_str() == Some("tools/call") && std::env::var("BRIDGE_SCRIPT_RECORD").is_ok() {
                    writeln!(out, "CALL {}", v["params"]["name"].as_str().unwrap_or("")).unwrap();
                    out.flush().unwrap();
                }
                let reply = match v["method"].as_str() {
                    Some("initialize") => {
                        serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"script","version":"0"}}})
                    }
                    Some("tools/list") => {
                        serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"cf_load"},{"name":"infobase_delete"},{"name":"task_status"}]}})
                    }
                    Some("tools/call") => {
                        // Взялся за долгую работу и не отвечает — так ведёт
                        // себя `cf_decompile` на большой конфигурации. На
                        // нём проверяется отмена в `local::call`: без неё
                        // тест стоял бы весь срок вызова, то есть час.
                        if std::env::var("BRIDGE_SCRIPT_HANG").is_ok() {
                            std::thread::sleep(std::time::Duration::from_secs(600));
                            continue;
                        }
                        let mut text = format!("child ran {}", v["params"]["name"].as_str().unwrap_or(""));
                        if std::env::var("BRIDGE_SCRIPT_ARGS").is_ok() {
                            text = format!("{text} args={}", v["params"]["arguments"]);
                        }
                        // Real MCP tool errors carry isError:true — the limit
                        // reply must shape it the same way, since the bridge's
                        // prefilter now anchors on that ASCII key.
                        let is_error = std::env::var("BRIDGE_SCRIPT_LIMIT").is_ok();
                        if is_error {
                            text = "ошибка сервера: превышено предельное количество подключений".into();
                        }
                        serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}],"isError":is_error}})
                    }
                    Some("notifications/cancelled") => {
                        writeln!(out, "child saw cancel {}", v["params"]["requestId"]).unwrap();
                        out.flush().unwrap();
                        continue;
                    }
                    _ => continue,
                };
                writeln!(out, "{reply}").unwrap();
                out.flush().unwrap();
            }
            std::process::exit(0);
        }
        // Ignores EOF on stdin: a server that does not exit when the client goes.
        if std::env::var("BRIDGE_LINGER").is_ok() {
            let mut s = String::new();
            while std::io::stdin().read_line(&mut s).map(|n| n > 0).unwrap_or(false) {}
            std::thread::sleep(std::time::Duration::from_secs(60));
            std::process::exit(0);
        }
        // Reads one line and leaves without answering.
        if std::env::var("BRIDGE_DIE_AFTER_READ").is_ok() {
            let mut s = String::new();
            let _ = std::io::stdin().read_line(&mut s);
            std::process::exit(0);
        }
    }

    /// `Cfg` для тестов: белый список и каталог проекта (временный, не
    /// git-репозиторий — хватает для путей, где `project_status` обязан
    /// просто ответить ошибкой быстро, без настоящего git).
    /// Комплект для правил: `door::may` читает из него книгу допуска, а её здесь нет — каталога не существует вовсе, и книга
    /// выходит пустой. Для этих тестов это и нужно: спрашивают они про агентов ЭТОГО компьютера, чьё ребро строится из настроек, а
    /// не из зачислений. Временного каталога не заводим нарочно — он требовал бы жить дольше возвращённых правил.
    fn test_kit() -> Kit {
        Kit::at(std::env::temp_dir().join("onec-bridge-rules-no-such-dir"))
    }

    /// Кто спрашивает в этих тестах — агенты этого компьютера, и сужать им нечем. Названо помощником, а не литералом в пятнадцати
    /// местах: случай у них один, и разъехаться ему незачем.
    fn me() -> crate::access::Asking {
        crate::access::Asking { who: crate::access::Asker::Mine, agreed: crate::access::Ability::every() }
    }

    /// Те же агенты, но с названным объявлением ТОЙ стороны — для тестов, которым нужно сказать, что сторона у себя запретила.
    fn me_agreeing(peer: crate::wire::Ceiling) -> crate::access::Asking {
        crate::access::Asking {
            who: crate::access::Asker::Mine,
            // Перевод потолка в умения — та же одна функция, что в работе. Напиши тест набор руками, перевод стал бы вторым, и тест
            // остался бы зелёным при сломанном настоящем.
            agreed: crate::access::agreed_now(peer),
        }
    }

    fn test_cfg(allowed: &[&str]) -> Cfg {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().tools = allowed.iter().map(|s| s.to_string()).collect();
        cfg.current_mut().project = std::env::temp_dir().to_string_lossy().into_owned();
        // Эти тесты писаны до потолка записи и проверяют другое (белый
        // список `tools`, переключатель, рестарт) — им нужен прежний
        // «всё разрешено по списку», не пустая строка, которая с решения
        // владельца 1.11 значит `read_only` по умолчанию. Сам потолок
        // проверяют отдельные тесты ниже, с `read_only` явно.
        cfg.with_access("read_write")
    }

    fn rules(allowed: &[&str], running: usize) -> Rules {
        rules_with(allowed, running, Arc::new(AtomicBool::new(true)))
    }

    /// Как `rules`, но с заданным переключателем — чтобы тест мог выключать
    /// и включать MCP прямо посреди разговора. `rebuild` — заглушка: эти
    /// тесты не меняют `live` после создания, так что рестарт никогда не
    /// срабатывает и пересборщик не зовётся.
    fn rules_with(allowed: &[&str], running: usize, enabled: Arc<AtomicBool>) -> Rules {
        peer_rules(allowed, running, enabled, crate::wire::Ceiling::Full)
    }

    /// Как `rules_with`, но с названным потолком ТОЙ машины: «второй стороны нет» и «вторая сторона запретила» — разные случаи,
    /// и тест обязан уметь сказать который.
    fn peer_rules(allowed: &[&str], running: usize, enabled: Arc<AtomicBool>, peer: crate::wire::Ceiling) -> Rules {
        Rules::for_vrunner(
            Live::new(test_cfg(allowed)),
            std::path::PathBuf::new(),
            std::sync::Arc::new(|_: &Cfg| Ok(tokio::process::Command::new("rebuild-unused"))),
            std::sync::Arc::new(move || running),
            enabled,
            test_kit(),
            // Объявление ТОЙ стороны тест по-прежнему называет потолком провода — им он и приезжает.
            me_agreeing(peer),
        )
    }

    /// Как `rules`, но с потолком записи «только чтение» — для тестов этой
    /// правки (решение владельца 2.11: канал vrunner под этим потолком не
    /// предлагает ничего). Прочие тесты файла проверяют другое и ждут
    /// прежнего «читай-пиши» — см. довод у `test_cfg`.
    fn rules_read_only(allowed: &[&str], running: usize) -> Rules {
        let r = rules(allowed, running);
        let cfg = r.live.get().1.with_access("read_only");
        r.live.set(cfg);
        r
    }

    /// Журнал, который ничего не делает — тестам, которым нужны только ответы агенту.
    fn no_log() -> Sink {
        Arc::new(|_: Event| {})
    }

    /// Строка-ответ с этим `id` уже встретилась среди накопленных строк.
    fn has_reply(text: &str, id: i64) -> bool {
        text.lines().any(|l| serde_json::from_str::<Value>(l).ok().is_some_and(|v| v["id"] == id))
    }

    /// Читать из `r` в `got`, пока `pred` по накопленному тексту не станет
    /// true или не истечёт `budget`. Опрос вместо фиксированной паузы: под
    /// нагрузкой (полный прогон тестов) спавн и обмен с ребёнком иногда
    /// занимают дольше любой разумной константы — тест должен ждать
    /// условие, а не угадывать время.
    async fn read_until(
        r: &mut (impl AsyncRead + Unpin),
        got: &mut Vec<u8>,
        pred: impl Fn(&str) -> bool,
        budget: std::time::Duration,
    ) -> bool {
        let deadline = std::time::Instant::now() + budget;
        let mut buf = [0u8; 4096];
        loop {
            if pred(&String::from_utf8_lossy(got)) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match tokio::time::timeout(remaining.min(std::time::Duration::from_millis(50)), r.read(&mut buf)).await {
                Ok(Ok(0)) => return false,
                Ok(Ok(n)) => got.extend_from_slice(&buf[..n]),
                Ok(Err(_)) => return false,
                Err(_) => {}
            }
        }
    }

    /// Drive the bridge: send the lines, wait, close; return the JSON replies,
    /// the raw output and the child's exit code.
    async fn talk(child_env: (&str, &str), rules: Rules, send: &[&str]) -> (Vec<serde_json::Value>, String, i32) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, Ok(child(child_env)), rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        for l in send {
            w.write_all(l.as_bytes()).await.unwrap();
            w.write_all(b"\n").await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        w.shutdown().await.unwrap();
        let mut got = String::new();
        tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
        let (code, _) = rx.await.unwrap();
        (got.lines().filter_map(|l| serde_json::from_str(l).ok()).collect(), got, code)
    }

    #[test]
    fn connection_env_is_passed_verbatim() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().base_path = "C:\\Bases\\Бух".into();
        cfg.current_mut().db_password = "па\"роль".into();
        cfg.current_mut().project = "C:\\proj\\Бух".into();
        let c = vrunner_command(&cfg, std::path::Path::new("T")).into_std();
        let env: std::collections::HashMap<_, _> =
            c.get_envs().filter_map(|(k, v)| v.map(|v| (k.to_string_lossy().to_string(), v.to_string_lossy().to_string()))).collect();
        assert_eq!(env["VRUNNER_IBCONNECTION"], "/FC:\\Bases\\Бух");
        assert_eq!(env["VRUNNER_DBUSER"], "Администратор");
        assert_eq!(env["VRUNNER_DBPWD"], "па\"роль");
        assert_eq!(env["GIT_TERMINAL_PROMPT"], "0");
        let sep = std::path::MAIN_SEPARATOR;
        let bin = format!("T{sep}vrunner{sep}bin");
        let git = if cfg!(windows) { format!("T{sep}git{sep}cmd") } else { format!("T{sep}git{sep}bin") };
        // Background tasks of vrunner-mcp re-exec `oscript` from PATH; git is the bridge's own.
        assert!(env["PATH"].starts_with(&format!("{bin}{}{git}", if cfg!(windows) { ';' } else { ':' })), "{}", env["PATH"]);
        assert_eq!(c.get_current_dir().unwrap(), std::path::Path::new("C:\\proj\\Бух"));
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        // Обе ветки проверяются по тому, что получилось, а не тем же решением,
        // которое на результат влияло (иначе тест зелен при любом ответе).
        // На машине без живого `DISPLAY`, но с `xvfb-run`, команда обёрнута
        // (`ops_host::with_display`): `xvfb-run`, `-a`, прежняя программа, и
        // только потом `mcp.os`. В CI (`ubuntu-24.04` без `DISPLAY`) берётся
        // именно эта ветка — проверка обязана работать там, а не молчать.
        let prog = c.get_program().to_string_lossy().to_string();
        if prog.ends_with("xvfb-run") {
            assert_eq!(args[0], "-a", "{args:?}");
            assert!(args[1].contains("oscript"), "{args:?}");
            assert!(args[2].ends_with("mcp.os"), "{args:?}");
            assert_eq!(args.len(), 3, "{args:?}");
        } else {
            assert!(prog.contains("oscript"), "{prog}");
            assert!(args[0].ends_with("mcp.os"), "{args:?}");
            assert_eq!(args.len(), 1, "{args:?}");
        }
    }

    #[test]
    fn connection_args_carry_the_base_and_its_user() {
        let mut cfg = crate::cfg::filled_for_test();
        cfg.current_mut().base_path = "C:\\Bases\\Бух".into();
        cfg.current_mut().db_user = "mcp".into();
        cfg.current_mut().db_password = "p w".into();
        let a = connection_args(&cfg);
        assert_eq!(a["ibconnection"], "/FC:\\Bases\\Бух");
        assert_eq!(a["db-user"], "mcp");
        assert_eq!(a["db-pwd"], "p w");
        cfg.current_mut().db_password = String::new();
        assert!(connection_args(&cfg).get("db-pwd").is_none(), "an empty password is not sent as a value");
    }

    #[tokio::test]
    async fn list_is_filtered_and_extended_through_the_bridge() {
        let (replies, raw, _) =
            talk(("BRIDGE_SCRIPT", "1"), rules(&["cf_load"], 0), &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#]).await;
        assert_eq!(replies.len(), 1, "{raw}");
        let names: Vec<&str> = replies[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["cf_load", "project_status", "project_pull", "project_push"]);
    }

    /// **Дорога СТОРОНЫ, а не местного агента: зачисленный компьютер получает инструменты, незачисленный — ни одного.**
    ///
    /// Чем опасен случай (Important ревью задачи 2): все прочие правила этого файла собраны с тождеством «агенты этого
    /// компьютера», а сочетание «агенты этого компьютера плюс объявленное той стороной чтение» в работе невозможно вовсе — второй
    /// стороны у местного агента нет. То есть дорога стороны не была покрыта ни одной пробой моста, и ровно этой дырой прошёл
    /// Critical ревью: пара B теряла инструменты целиком, а прогон оставался зелёным.
    ///
    /// Книга допуска здесь НАСТОЯЩАЯ, на диске, и читает её `door::may` сама — подменить её нечем, и проба меряет ту самую дорогу,
    /// по которой ходит вызов стороны.
    ///
    /// **Чего здесь НЕ сторожится: «незачисленному не дают».** Такого утверждения у двери и нет: до вызова поток проходит живой
    /// допуск (`peer::Admission`), и спрашивают дверь только о допущенном ключе — в паре B это вообще единственный источник права
    /// стороны. Проба про «чужой ключ» сторожила бы здесь то, чего дверь не решает, и краснела бы на верной починке.
    #[tokio::test]
    async fn a_party_gets_the_tools_and_loses_the_writing_ones_when_it_declared_read_only() {
        let dir = crate::project::tempdir::Dir::new();
        let kit = Kit::at(dir.path());
        let key = iroh::SecretKey::from_bytes(&[23; 32]).public();
        let cfg = test_cfg(&["cf_load"]);
        let mut enrolled = crate::enrolled::Book::open(kit.state()).expect("пустая книга допуска");
        enrolled
            .enroll(&cfg.current().id(), key, "ноутбук", true, crate::wire::Side::WithAgents, None)
            .expect("зачисление стороны к карточке стенда");

        let party_rules = |declared: crate::wire::Ceiling| {
            Rules::for_vrunner(
                Live::new(cfg.clone()),
                std::path::PathBuf::new(),
                std::sync::Arc::new(|_: &Cfg| Ok(tokio::process::Command::new("rebuild-unused"))),
                std::sync::Arc::new(|| 0),
                Arc::new(AtomicBool::new(true)),
                kit.clone(),
                crate::access::Asking {
                    // Доказательство допуска собрано дорогой пробы: в продуктовой сборке его негде взять мимо `peer::Admission`.
                    who: crate::access::Asker::Admitted(crate::peer::Admitted::for_test(key, cfg.current().id(), false)),
                    agreed: crate::access::agreed_now(declared),
                },
            )
        };
        let names_now = |replies: &[serde_json::Value]| -> Vec<String> {
            replies[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
        };

        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            party_rules(crate::wire::Ceiling::Full),
            &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#],
        )
        .await;
        assert!(names_now(&replies).contains(&"cf_load".to_string()), "сторона получает инструменты карточки: {raw}");

        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            party_rules(crate::wire::Ceiling::ReadOnly),
            &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#],
        )
        .await;
        assert_eq!(
            names_now(&replies),
            ["project_status", "project_pull", "project_push"],
            "а объявив у себя чтение, теряет пишущие и оставляет git: {raw}"
        );
    }

    /// **Дорога своих git-инструментов тоже спрашивает дверь** (задача 2б).
    ///
    /// Чем опасен случай: `Route::OurCall` не спрашивала её вовсе, и под старой моделью так и было задумано — право «Запись
    /// данных» этих трёх инструментов не касается, они про исходники в git. Но «доступа нет» — не граница права, а ответ на
    /// «допущен ли спрашивающий вообще»: ключ, которому доступ не предоставлен (или уже отозван), получал каталог проекта базы
    /// ровно так же, как до отзыва. Граница же права записи осталась где была — её сторожит соседняя проба
    /// (`a_host_tools_call_is_refused_under_the_ceiling_but_our_git_tools_are_not`).
    ///
    /// Стенд — дорога СТОРОНЫ: книга допуска настоящая, на диске, и читает её `door::may` сама. Обе половины меряются одним
    /// стендом нарочно: разница между ними ровно одна — есть ли у ключа запись.
    #[tokio::test]
    async fn the_project_tools_ask_the_door_too() {
        let dir = crate::project::tempdir::Dir::new();
        let kit = Kit::at(dir.path());
        let key = iroh::SecretKey::from_bytes(&[29; 32]).public();
        let cfg = test_cfg(&[]);
        let party_rules = || {
            Rules::for_vrunner(
                Live::new(cfg.clone()),
                std::path::PathBuf::new(),
                std::sync::Arc::new(|_: &Cfg| Ok(tokio::process::Command::new("rebuild-unused"))),
                std::sync::Arc::new(|| 0),
                Arc::new(AtomicBool::new(true)),
                kit.clone(),
                crate::access::Asking {
                    // Принимали МЫ (`we_dialled` — `false`): на этой дороге запись о стороне обязана быть, и её отсутствие
                    // значит отзыв, а не пару B.
                    who: crate::access::Asker::Admitted(crate::peer::Admitted::for_test(key, cfg.current().id(), false)),
                    agreed: crate::access::Ability::every(),
                },
            )
        };
        let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_status","arguments":{}}}"#;

        // Записи у ключа нет — доступ не предоставлен, и каталога проекта он не получает.
        let (replies, raw, _) = talk(("BRIDGE_SCRIPT", "1"), party_rules(), &[call]).await;
        assert_eq!(replies.len(), 1, "{raw}");
        assert_eq!(replies[0]["result"]["isError"], true, "{raw}");
        assert_eq!(replies[0]["result"]["content"][0]["text"].as_str().unwrap(), NO_ACCESS_TEXT, "{raw}");

        // А с записью тот же вызов исполняется — своей ошибкой git на каталоге без репозитория, не отказом двери.
        let mut enrolled = crate::enrolled::Book::open(kit.state()).expect("пустая книга допуска");
        enrolled
            .enroll(&cfg.current().id(), key, "ноутбук", true, crate::wire::Side::WithAgents, None)
            .expect("зачисление стороны к карточке стенда");
        let (replies, raw, _) = talk(("BRIDGE_SCRIPT", "1"), party_rules(), &[call]).await;
        assert_eq!(replies.len(), 1, "{raw}");
        let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
        // Отказов у двери на этой дороге ровно три, и набор ЗАКРЫТ: приговоров четыре, матч по ним исчерпывающий, четвёртый —
        // «да». Поэтому «ни один из трёх» и значит «вызов до git дошёл» — смени приговор на любой другой, и проба покраснеет
        // (Medium ревью задачи 2б: прежде здесь стояли два `assert_ne!`, и подмена на третий текст проходила молча).
        for refusal in [NO_ACCESS_TEXT, PAUSED_TEXT, PROJECT_FILES_TEXT] {
            assert_ne!(text, refusal, "зачисленной стороне обмен файлами проекта разрешён, а вызов отказан дверью: {raw}");
        }
    }

    /// **На карточке с базой НА ТОЙ СТОРОНЕ, которой ещё ни разу не звонили, git-инструменты местного агента работают**
    /// (Critical ревью задачи 2б и решение владельца по сомнению 2).
    ///
    /// Чем опасен случай, дважды: каталог проекта лежит на МОЁМ диске и к месту базы отношения не имеет, а книга переходника
    /// такую карточку пропускала вовсе — ни базы, ни ребра, и дверь отвечала «доступа нет». Это штатная карточка разработчика, и
    /// до задачи 2б `project_status`/`pull`/`push` на ней работали. Первая починка завела ребро в чужую базу — но право хозяина
    /// машины на свой каталог не должно зависеть и от него: **право — это то, что кто-то выдал, а своего каталога на своём диске
    /// мне не выдаёт никто.** Поэтому дверь судит здесь только СТОРОНУ, и карточка без партнёра перестала быть случаем вовсе.
    ///
    /// Стенд потому и строит `base_here = false` БЕЗ единой записи о партнёре: дальнего конца у такой карточки нет, назвать его
    /// нечем — и спрашивать не о чем. Ни один другой стенд моста такой карточки не строит, и ровно поэтому дыра прошла мимо 1686
    /// зелёных проб.
    #[tokio::test]
    async fn the_project_tools_work_on_a_card_that_was_never_dialled() {
        let dir = crate::project::tempdir::Dir::new();
        let kit = Kit::at(dir.path());
        let mut cfg = test_cfg(&[]);
        cfg.current_mut().base_here = false;

        let rules = Rules::for_vrunner(
            Live::new(cfg),
            std::path::PathBuf::new(),
            std::sync::Arc::new(|_: &Cfg| Ok(tokio::process::Command::new("rebuild-unused"))),
            std::sync::Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            kit,
            me(),
        );
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules,
            &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_status","arguments":{}}}"#],
        )
        .await;
        assert_eq!(replies.len(), 1, "{raw}");
        let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
        for refusal in [NO_ACCESS_TEXT, PAUSED_TEXT, PROJECT_FILES_TEXT] {
            assert_ne!(text, refusal, "папка проекта — моя, и ни место базы, ни отсутствие партнёра её не касаются: {raw}");
        }
    }

    #[tokio::test]
    async fn disabled_tool_never_reaches_the_child() {
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules(&["cf_load"], 0),
            &[r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"infobase_delete","arguments":{}}}"#],
        )
        .await;
        assert_eq!(replies.len(), 1, "{raw}");
        assert_eq!(replies[0]["result"]["isError"], true);
        assert!(replies[0]["result"]["content"][0]["text"].as_str().unwrap().contains("1c-connect.toml"));
        assert!(!raw.contains("child ran"));
    }

    /// Круг исправления, находка владельца 2.11: потолок «Запись в базу»
    /// снимает из `tools/list` только то, что приходит из `[host] tools`
    /// (здесь — `cf_load`, который ребёнок вернул бы наряду с прочим и
    /// который мост под `read_write` пропустил бы). Свои git-инструменты
    /// (`project_status`/`pull`/`push`) в списке остаются — граница потолка
    /// «данные в базе», не «любая запись», и git сюда не входит.
    #[tokio::test]
    async fn tools_list_drops_only_the_host_tools_list_under_the_read_only_ceiling() {
        let (replies, raw, _) =
            talk(("BRIDGE_SCRIPT", "1"), rules_read_only(&["cf_load"], 0), &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#]).await;
        assert_eq!(replies.len(), 1, "{raw}");
        let names: Vec<&str> = replies[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["project_status", "project_pull", "project_push"], "{raw}");
    }

    /// `cf_load` (из `[host] tools`, меняет данные в базе) отказывает своим
    /// текстом про потолок — не про выключенные MCP (`DISABLED_TEXT`) и не
    /// про «выключен в 1c-connect.toml» ([host] tools): причина другая, и
    /// разработчик чинит другое. `project_status` (git, не база) под тем же
    /// **Потолок ТОЙ машины гасит пишущие инструменты так же, как свой** (дыра контракта, найдена 11.11).
    ///
    /// Запрет любой стороны сильнее разрешения другой (решение владельца 1.11). Своя машина здесь разрешает запись — и до этой
    /// правки чужой запрет до ребёнка не доезжал вовсе: он складывался, показывался человеку в карточке и писался в книгу, а
    /// пишущий инструмент исполнялся как ни в чём не бывало.
    #[tokio::test]
    async fn the_other_machines_ceiling_refuses_a_writing_tool_too() {
        // Машина СВОЯ разрешает: потолок read_write, карточка не запрещает.
        let rules = peer_rules(&["cf_load"], 0, Arc::new(AtomicBool::new(true)), crate::wire::Ceiling::ReadOnly);
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules,
            &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#],
        )
        .await;
        assert_eq!(replies.len(), 1, "{raw}");
        assert_eq!(replies[0]["result"]["isError"], true, "{raw}");
        assert_eq!(replies[0]["result"]["content"][0]["text"].as_str().unwrap(), VRUNNER_CEILING_TEXT, "{raw}");
        assert!(!raw.contains("child ran"), "до ребёнка вызов доходить не должен: {raw}");
    }

    /// потолком ИСПОЛНЯЕТСЯ — круг исправления, находка владельца 2.11:
    /// граница потолка — данные в базе, а не любая запись.
    #[tokio::test]
    async fn a_host_tools_call_is_refused_under_the_ceiling_but_our_git_tools_are_not() {
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules_read_only(&["cf_load"], 0),
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"project_status","arguments":{}}}"#,
            ],
        )
        .await;
        assert_eq!(replies.len(), 2, "{raw}");
        let refused = replies.iter().find(|r| r["id"] == 1).unwrap();
        assert_eq!(refused["result"]["isError"], true, "{raw}");
        let text = refused["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(text, VRUNNER_CEILING_TEXT, "{raw}");
        assert!(!text.contains("1c-connect.toml"), "{raw}");
        assert_ne!(text, DISABLED_TEXT, "{raw}");
        assert!(!raw.contains("child ran"), "cf_load не должен был дойти до ребёнка: {raw}");
        // project_status исполнился (своей ошибкой на каталоге без git — см.
        // our_tool_runs_in_its_own_task_and_the_child_keeps_answering), а не
        // отказан потолком: текст отказа потолка — ровно VRUNNER_CEILING_TEXT.
        let status = replies.iter().find(|r| r["id"] == 2).unwrap();
        assert_eq!(status["result"]["content"][0]["type"], "text", "{raw}");
        assert_ne!(status["result"]["content"][0]["text"], VRUNNER_CEILING_TEXT, "{raw}");
    }

    #[tokio::test]
    async fn platform_call_is_refused_while_the_configurator_runs() {
        let req = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        let (replies, raw, _) = talk(("BRIDGE_SCRIPT", "1"), rules(&["cf_load"], 2), &[req]).await;
        assert!(replies[0]["result"]["content"][0]["text"].as_str().unwrap().contains("закройте Конфигуратор"), "{raw}");
        let (replies, raw, _) = talk(("BRIDGE_SCRIPT", "1"), rules(&["cf_load"], 0), &[req]).await;
        assert_eq!(replies[0]["result"]["content"][0]["text"], "child ran cf_load", "{raw}");
    }

    #[tokio::test]
    async fn a_tool_call_is_refused_while_mcp_are_off() {
        // MCP выключены уже на старте соединения: ребёнок, успев спавниться,
        // уходит в спячку на первом же такте проверки (`EpochEnd::Dormant`,
        // решение владельца 31.10, — простаивающий ребёнок не должен держать
        // сеанс 1С), и initialize/tools/list отвечаются уже без него (см.
        // ветки `stdin: None` в `handle_request`). Единственное, что до
        // ребёнка не должно дойти НИ В КАКОМ случае, — сам вызов инструмента;
        // "CALL cf_load" — метка, которую он пишет, только когда и если
        // увидел tools/call (см. BRIDGE_SCRIPT_RECORD).
        let enabled = Arc::new(AtomicBool::new(false));
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT_RECORD", "1"),
            rules_with(&["cf_load"], 0, enabled),
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#,
            ],
        )
        .await;
        assert!(!raw.contains("CALL cf_load"), "ребёнок не должен был увидеть вызов: {raw}");
        let call = replies.iter().find(|r| r["id"] == 3).unwrap();
        assert_eq!(call["result"]["isError"], true);
        // Начало отказа, а не весь текст: хвост зависит от того, заперт ли
        // сейчас холодный замок окна (`bridge::gate_reason`), а тест — про гейт.
        assert!(call["result"]["content"][0]["text"].as_str().unwrap_or_default().starts_with(DISABLED_PREFIX), "{raw}");
        assert!(replies.iter().any(|r| r["id"] == 1), "initialize должен был ответить: {raw}");
        assert!(replies.iter().any(|r| r["id"] == 2), "tools/list должен был ответить: {raw}");
    }

    /// Пока замок заперт, MCP не выключены человеком — их нельзя включить, и
    /// совет «включите переключатель» был бы ложью: в отказе едет причина.
    #[test]
    fn the_refusal_carries_the_off_reason() {
        assert_eq!(disabled_text(None), DISABLED_TEXT);
        assert_eq!(disabled_text(Some("не задан пользователь базы")), "Доступ к 1С выключен в 1c-connect: не задан пользователь базы");
    }

    #[tokio::test]
    async fn the_mcp_port_gates_only_tools_call_while_off() {
        // inject == false (777N, mcp-1c) + переключатель выключен: гейт на
        // tools/call — единственное, что этот порт делает. Неизвестный
        // метод и уведомление проходят насквозь, как и раньше у
        // pipe_process, и ответ на tools/call — только отказ, который
        // никогда не превращается в Forward/PlatformCall (их тут вообще
        // нет: этот путь не вызывает route_request_with).
        let rules = Rules::for_mcp(Arc::new(AtomicBool::new(false)), test_kit(), me());
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, Ok(child(("BRIDGE_SCRIPT_RECORD", "1"))), rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        for l in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            r#"{"jsonrpc":"2.0","method":"кто-то/вендорский"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#,
        ] {
            w.write_all(l.as_bytes()).await.unwrap();
            w.write_all(b"\n").await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        w.shutdown().await.unwrap();
        let mut got = String::new();
        tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
        assert!(!got.contains("CALL cf_load"), "гейт должен был поймать tools/call: {got}");
        assert!(!got.contains("-32601"), "неизвестный метод не должен получать ответ моста: {got}");
        let replies: Vec<Value> = got.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        assert!(replies.iter().any(|r| r["id"] == 1), "initialize должен был пройти насквозь: {got}");
        let call = replies.iter().find(|r| r["id"] == 2).unwrap();
        assert!(call["result"]["content"][0]["text"].as_str().unwrap_or_default().starts_with(DISABLED_PREFIX), "{got}");
    }

    #[tokio::test]
    async fn a_tools_call_without_an_id_never_reaches_the_child() {
        // Нет id — отвечать нечем, а пропустить вызов — значит исполнить его
        // побочный эффект (cf_load) без единого следа в ответах агенту.
        // Отбой всегда, независимо от переключателя (решение заказчика).
        let call = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        for on in [false, true] {
            let (replies, raw, _) =
                talk(("BRIDGE_SCRIPT_RECORD", "1"), rules_with(&["cf_load"], 0, Arc::new(AtomicBool::new(on))), &[call]).await;
            assert!(replies.is_empty(), "вызову без id отвечать нечем (переключатель {on}): {raw}");
            assert!(!raw.contains("cf_load"), "ребёнок не должен был увидеть вызов (переключатель {on}): {raw}");
        }
    }

    #[tokio::test]
    async fn the_mcp_port_forwards_junk_only_when_the_switch_is_on() {
        // Второе ревью: гейт по tools_call_id пропускал насквозь всё, что
        // сам не опознал (батч, мусор) — пока выключено, это лазейка. Теперь
        // наоборот: вперёд уходит только уверенно безопасное, остальное —
        // закрыто по умолчанию. Включено — труба прозрачна, как и была.
        async fn drive(on: bool) -> String {
            let rules = Rules::for_mcp(Arc::new(AtomicBool::new(on)), test_kit(), me());
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let (tx, _rx) = tokio::sync::oneshot::channel();
            tokio::spawn(pipe_jsonrpc(theirs, Ok(child(("BRIDGE_SCRIPT_RECORD", "1"))), rules, no_log(), move |code, _by_us, err| {
                let _ = tx.send((code, err));
            }));
            let (r, mut w) = tokio::io::split(ours);
            for l in [r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, "junk"] {
                w.write_all(l.as_bytes()).await.unwrap();
                w.write_all(b"\n").await.unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            w.shutdown().await.unwrap();
            let mut got = String::new();
            tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
            got
        }

        let off = drive(false).await;
        assert!(!off.contains("GOT"), "батч и мусор не должны были дойти до ребёнка, пока MCP выключены: {off}");

        let on = drive(true).await;
        assert!(on.contains(r#"GOT [{"jsonrpc":"2.0","id":1,"method":"ping"}]"#), "{on}");
        assert!(on.contains("GOT junk"), "{on}");
    }

    #[tokio::test]
    async fn the_mcp_off_path_journals_unrecognised_lines_once_per_connection() {
        // A banner or a keepalive repeating on every line must not fill the
        // journal with identical entries, and a bare newline (an empty line
        // frame) must not produce one at all.
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let log: Sink = Arc::new(move |e: Event| {
            if let Event::Warn(w) = e {
                seen2.lock().unwrap().push(w);
            }
        });
        let rules = Rules::for_mcp(Arc::new(AtomicBool::new(false)), test_kit(), me());
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, Ok(child(("BRIDGE_SCRIPT_RECORD", "1"))), rules, log, move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        for l in ["junk1", "", "junk2", "junk3"] {
            w.write_all(l.as_bytes()).await.unwrap();
            w.write_all(b"\n").await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        w.shutdown().await.unwrap();
        let mut got = String::new();
        tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
        assert!(!got.contains("GOT"), "ничего не должно было дойти до ребёнка: {got}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "одна запись на всё соединение, не на каждую строку: {seen:?}");
        assert!(seen[0].contains("не пишутся"), "{}", seen[0]);
    }

    /// Решение владельца 31.10 меняет и эту проверку: выключенный мост
    /// Круг исправления 3, пункт 2: доказывает отказ стража СКВОЗЬ
    /// `pipe_jsonrpc` целиком, не только у `mcp_command_guarded` в изоляции.
    /// `rebuild` здесь — не тестовая заглушка, а настоящая функция с
    /// внутренним счётчиком: первый вызов отказывает словами (как отказал
    /// бы `mcp_command_guarded`, застав чужого владельца порта), второй и
    /// далее — успешная сборка (порт снова наш). Два свойства:
    /// 1. первый вызов на соединении получает ОТКАЗ СО СЛОВАМИ причины —
    ///    не тишину, не разрыв соединения, не зависший вызов;
    /// 2. ВТОРОЙ вызов на ТОМ ЖЕ соединении — выздоравливает: уходит
    ///    настоящему ребёнку без какого-либо перезапуска агента. Второе
    ///    важнее первого: ради него и выбрана деградированная ветка вместо
    ///    отказа при `dispatch`.
    #[tokio::test]
    async fn a_guard_refusal_degrades_with_the_reason_and_the_next_call_recovers_without_restarting_the_agent() {
        let attempts = Arc::new(AtomicU64::new(0));
        let make_cmd = {
            let attempts = attempts.clone();
            move |_: &Cfg| {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    // Та же форма текста, что и у настоящего стража
                    // (`publication::refuse_unless_ours`): порт назван,
                    // причина названа.
                    Err("порт 8081 занят не нами (его слушает pid 999, у нашего httpd pid 111) — пароль базы не отправлен".to_string())
                } else {
                    Ok(child(("BRIDGE_SCRIPT_RECORD", "1")))
                }
            }
        };
        let cfg = test_cfg(&["cf_load"]);
        // Первый вызов `make_cmd` — здесь же, до спавна: та самая попытка,
        // что отказывает (счётчик == 0).
        let cmd0 = make_cmd(&cfg);
        let rules = Rules::for_vrunner(
            Live::new(cfg.clone()),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        let mut lines = tokio::io::BufReader::new(r).lines();

        // Первый вызов: отказ стража ДО того, как команда родилась —
        // словами причины, не тишина и не разрыв соединения.
        w.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply1 = wait_line(&mut lines, |l| l.starts_with('{')).await;
        assert!(reply1.contains("занят не нами"), "{reply1}");
        assert!(reply1.contains("id\":1"), "{reply1}");

        // Второй вызов на ТОМ ЖЕ соединении, без перезапуска агента: порт
        // снова наш (счётчик >= 1) — доходит до настоящего ребёнка.
        w.write_all(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply2 = wait_line(&mut lines, |l| l.starts_with('{')).await;
        assert!(reply2.contains("child ran cf_load"), "{reply2}");
        assert!(!reply2.contains("занят не нами"), "{reply2}");
        w.shutdown().await.unwrap();
    }

    /// больше не держит ребёнка живым между вызовами — первый вызов отвечает
    /// отказом без него (спячка, `EpochEnd::Dormant`), а включение поднимает
    /// СВЕЖЕГО ребёнка тем же рестартом, что и смена параметров (`rebuild`).
    /// Поэтому `rebuild` здесь — рабочая команда, не заглушка `rules_with`:
    /// до этого решения рестарт при одном включённом переключателе и вовсе
    /// не звался, и заглушки хватало.
    #[tokio::test]
    async fn flipping_the_switch_mid_connection_starts_serving() {
        let enabled = Arc::new(AtomicBool::new(false));
        let make_cmd = |_: &Cfg| Ok(child(("BRIDGE_SCRIPT", "1")));
        let cfg = test_cfg(&["cf_load"]);
        let rules = Rules::for_vrunner(
            Live::new(cfg.clone()),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            enabled.clone(),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, make_cmd(&cfg), rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        let mut lines = tokio::io::BufReader::new(r).lines();
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply1 = wait_line(&mut lines, |l| l.starts_with('{')).await;
        assert!(reply1.contains(DISABLED_PREFIX), "{reply1}");
        enabled.store(true, Ordering::Relaxed);
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply2 = wait_line(&mut lines, |l| l.starts_with('{')).await;
        assert!(reply2.contains("child ran cf_load"), "{reply2}");
        w.shutdown().await.unwrap();
    }

    /// Решение владельца 31.10, прямо: выключили MCP на разговоре, где
    /// ребёнок уже отвечал (рукопожатие прошло) — ребёнок освобождён
    /// (`EpochEnd::Dormant`, `grace_kill`+`drop(job)`, как у `AgentEof`), а
    /// само соединение держится; включили снова — свежий ребёнок поднят с
    /// переигранным рукопожатием, тем же приёмом, что и смена параметров
    /// (`restart_replays_the_handshake_and_the_client_sees_one_reply_per_request`).
    #[tokio::test]
    async fn disabling_mcp_mid_connection_releases_the_child_and_enabling_replays_the_handshake() {
        let enabled = Arc::new(AtomicBool::new(true));
        let cfg = test_cfg(&["cf_load"]);
        let live = Live::new(cfg.clone());
        let make_cmd = |_: &Cfg| Ok(child(("BRIDGE_SCRIPT_RECORD", "1")));
        let cmd0 = make_cmd(&cfg);
        let rules = Rules::for_vrunner(
            live,
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            enabled.clone(),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (mut r, mut w) = tokio::io::split(ours);
        let mut got: Vec<u8> = Vec::new();

        w.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        w.write_all(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 1), std::time::Duration::from_secs(10)).await,
            "нет ответа на initialize: {}",
            String::from_utf8_lossy(&got)
        );

        // Выключили — следующий вызов получает отказ, а до единственного на
        // тот момент ребёнка (он ещё жив, но праздный) не должен дойти вовсе:
        // мост обязан увести его в спячку раньше, чем отдаст ему вызов.
        enabled.store(false, Ordering::Relaxed);
        w.write_all(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 2), std::time::Duration::from_secs(10)).await,
            "нет ответа на вызов при выключенных MCP: {}",
            String::from_utf8_lossy(&got)
        );
        {
            let text = String::from_utf8_lossy(&got).into_owned();
            let replies: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
            let r2 = replies.iter().find(|r| r["id"] == 2).unwrap();
            assert!(r2["result"]["content"][0]["text"].as_str().unwrap_or_default().starts_with(DISABLED_PREFIX), "{text}");
            assert!(!text.contains("CALL cf_load"), "ребёнка нет — вызов не мог дойти ни до кого: {text}");
        }

        // Включили снова — свежий ребёнок поднимается, рукопожатие
        // переигрывается ему, и тот же вызов теперь доходит до него.
        enabled.store(true, Ordering::Relaxed);
        w.write_all(br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 3), std::time::Duration::from_secs(10)).await,
            "нет ответа после включения: {}",
            String::from_utf8_lossy(&got)
        );
        w.shutdown().await.unwrap();
        let mut tail = Vec::new();
        let _ = r.read_to_end(&mut tail).await;
        got.extend_from_slice(&tail);

        let text = String::from_utf8_lossy(&got).into_owned();
        let replies: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        assert_eq!(replies.iter().find(|r| r["id"] == 3).unwrap()["result"]["content"][0]["text"], "child ran cf_load", "{text}");
        // "GOT ..." печатает каждый ребёнок на каждую прочитанную строку
        // (см. __echo_child): рукопожатие дошло и до первого ребёнка (сам
        // вызов агента), и до второго, поднятого уже после включения
        // (переигранное) — ровно два раза, не один и не три.
        assert_eq!(text.matches(r#""method":"initialize""#).count(), 2, "{text}");
        // Вызов инструмента дошёл ровно один раз — от третьего запроса,
        // уже после включения; второй (пока выключено) не долетел никуда.
        assert_eq!(text.matches("CALL cf_load").count(), 1, "{text}");
    }

    #[tokio::test]
    async fn the_mcp_port_does_not_get_our_tools_injected() {
        let mut cmd = child(("BRIDGE_SCRIPT", "1"));
        cmd.env("BRIDGE_SCRIPT_ARGS", "1");
        let rules = Rules::for_mcp(Arc::new(AtomicBool::new(true)), test_kit(), me());
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, Ok(cmd), rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        for l in [
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{"x":1}}}"#,
        ] {
            w.write_all(l.as_bytes()).await.unwrap();
            w.write_all(b"\n").await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        w.shutdown().await.unwrap();
        let mut got = String::new();
        tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
        let replies: Vec<Value> = got.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let list = replies.iter().find(|r| r["id"] == 1).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(!names.iter().any(|n| n.starts_with("project_")), "{names:?}");
        let call = replies.iter().find(|r| r["id"] == 2).unwrap();
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"x\":1"), "{text}");
        assert!(!text.contains("ibconnection") && !text.contains("db-user"), "{text}");
    }

    /// Решение владельца — закрыть потолком vrunner (778N), не mcp-1c
    /// (777N): у того нет ни белого списка, ни своих инструментов, и
    /// разбор JSON-RPC он не ведёт вовсе (`inject == false`) — его потолок
    /// несёт сам ребёнок ключом `--access` (`mcp_command_guarded`). Этот
    /// тест ставит `read_only` в ту же `cfg`, что видел бы vrunner, и
    /// проверяет, что список и вызов по-прежнему приходят от ребёнка как
    /// есть — правка этого места не задела.
    #[tokio::test]
    async fn the_mcp_port_ignores_the_write_ceiling_entirely() {
        let mut rules = Rules::for_mcp(Arc::new(AtomicBool::new(true)), test_kit(), me());
        let cfg = crate::cfg::filled_for_test().with_access("read_only");
        rules.live = Live::new(cfg);
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"infobase_delete","arguments":{}}}"#,
            ],
        )
        .await;
        let list = replies.iter().find(|r| r["id"] == 1).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["cf_load", "infobase_delete", "task_status"], "{raw}");
        let call = replies.iter().find(|r| r["id"] == 2).unwrap();
        assert_eq!(call["result"]["content"][0]["text"], "child ran infobase_delete", "{raw}");
    }

    #[tokio::test]
    async fn a_session_limit_answer_adds_one_journal_line() {
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let log: Sink = Arc::new(move |e: Event| {
            if let Event::Warn(w) = e {
                seen2.lock().unwrap().push(w);
            }
        });
        let mut cmd = child(("BRIDGE_SCRIPT", "1"));
        cmd.env("BRIDGE_SCRIPT_LIMIT", "1");
        let (replies, raw, _) = {
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::spawn(pipe_jsonrpc(theirs, Ok(cmd), rules(&["task_status"], 0), log, move |code, _by_us, err| {
                let _ = tx.send((code, err));
            }));
            let (r, mut w) = tokio::io::split(ours);
            w.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"task_status","arguments":{}}}"#).await.unwrap();
            w.write_all(b"\n").await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            w.shutdown().await.unwrap();
            let mut got = String::new();
            tokio::io::BufReader::new(r).read_to_string(&mut got).await.unwrap();
            let _ = rx.await;
            (got.lines().filter_map(|l| serde_json::from_str(l).ok()).collect::<Vec<Value>>(), got, 0)
        };
        assert_eq!(replies.len(), 1, "{raw}");
        let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(SESSION_LIMIT_TEXT), "{text}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(seen[0].starts_with("агент не вошёл в базу") && seen[0].contains(SESSION_LIMIT_TEXT), "{}", seen[0]);
    }

    #[tokio::test]
    async fn our_tool_runs_in_its_own_task_and_the_child_keeps_answering() {
        // project_status against a directory that is not a repo fails fast
        // with isError — enough to prove the path; git itself is tested in project.rs.
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules(&["task_status"], 0),
            &[
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"project_status","arguments":{}}}"#,
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"task_status","arguments":{}}}"#,
            ],
        )
        .await;
        assert_eq!(replies.len(), 2, "{raw}");
        assert!(replies.iter().any(|r| r["id"] == 5 && r["result"]["content"][0]["text"] == "child ran task_status"));
        assert!(replies.iter().any(|r| r["id"] == 4 && r["result"]["content"][0]["type"] == "text"));
    }

    #[tokio::test]
    async fn cancel_of_our_task_is_swallowed_and_of_a_foreign_one_forwarded() {
        let (replies, raw, _) = talk(
            ("BRIDGE_SCRIPT", "1"),
            rules(&[], 0),
            &[
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"project_status","arguments":{}}}"#,
                r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":6}}"#,
                r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":99}}"#,
            ],
        )
        .await;
        assert!(raw.contains("child saw cancel 99"), "{raw}");
        assert!(!raw.contains("child saw cancel 6"), "{raw}");
        // Ours either finished first or was cancelled — never two answers for 6.
        assert!(replies.iter().filter(|r| r["id"] == 6).count() <= 1);
    }

    #[tokio::test]
    async fn a_child_that_ignores_eof_is_killed_when_the_channel_closes() {
        let t0 = std::time::Instant::now();
        let (_replies, _raw, code) = talk(("BRIDGE_LINGER", "1"), rules(&[], 0), &[r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#]).await;
        assert_ne!(code, 0, "a killed child does not exit 0");
        assert!(t0.elapsed() < std::time::Duration::from_secs(20), "killed within the grace period, not after 60 s");
    }

    #[test]
    fn thin_client_counts_as_a_running_platform() {
        // Имена — как их отдаёт `sysinfo` на Windows (Important 4.5: источник
        // списка сменился, правило отбора прежнее); учебные двойники в счёте,
        // посторонние процессы — нет.
        assert_eq!(count_platform(["1cv8c.exe", "1cv8.exe", "notepad.exe"]), 2);
        assert_eq!(count_platform(["1cv8t.exe", "1cv8ct.exe"]), 2);
        assert_eq!(count_platform(["explorer.exe", "1cv8s.exe", "my1cv8.exe"]), 0);
        assert_eq!(count_platform(std::iter::empty::<&str>()), 0);
    }

    #[tokio::test]
    async fn oversized_and_junk_agent_lines_get_an_error_reply() {
        let big =
            format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}", "x".repeat(crate::jsonrpc::LINE_LIMIT + 1));
        let (replies, raw, _) = talk(("BRIDGE_SCRIPT", "1"), rules(&[], 0), &[&big, "junk"]).await;
        assert!(!raw.contains("child ran"), "{}", &raw[..raw.len().min(200)]);
        let errors: Vec<_> = replies.iter().filter(|r| r["error"]["code"] == -32700).collect();
        assert_eq!(errors.len(), 2, "{replies:?}");
        assert!(errors.iter().all(|r| r["id"].is_null()));
    }

    #[tokio::test]
    async fn child_death_still_answers_pending_list_with_our_tools() {
        let (replies, raw, code) =
            talk(("BRIDGE_DIE_AFTER_READ", "1"), rules(&["cf_load"], 0), &[r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#]).await;
        assert_eq!(code, 0);
        assert_eq!(replies.len(), 1, "{raw}");
        assert_eq!(replies[0]["id"], 7);
        let names: Vec<&str> = replies[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["project_status", "project_pull", "project_push"]);
    }

    #[tokio::test]
    async fn a_child_that_dies_at_once_reports_a_redacted_stderr_tail() {
        // Coverage lost when pipe_process (and its own version of this test)
        // was deleted: pipe_jsonrpc carries the same on_exit/redact_text
        // wiring and deserves the same proof — a secret in the child's
        // stderr must never reach the journal in the clear.
        let (ours, theirs) = tokio::io::duplex(4096);
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(
            theirs,
            Ok(child(("BRIDGE_DIE", "ошибка подключения: --db-password hunter2"))),
            rules(&[], 0),
            no_log(),
            move |code, _by_us, err| {
                let _ = tx.send((code, err));
            },
        ));
        let (mut r, _w) = tokio::io::split(ours);
        let mut got = Vec::new();
        r.read_to_end(&mut got).await.unwrap(); // EOF: the stream closed
        let (code, err) = rx.await.unwrap();
        assert_eq!(code, 3);
        // `redact_text` затирает значение после флага, разделённого пробелом,
        // то есть получается `--db-password …`, а не `--db-password=…`.
        assert!(!err.contains("hunter2") && err.contains("--db-password") && err.contains('…'), "{err}");
    }

    /// 6B, главный сценарий: Zed держит одно соединение на весь сеанс и сам
    /// не переподключается. После «Сохранить» с новой базой второй вызов на
    /// ТОМ ЖЕ соединении обязан попасть к ребёнку, поднятому уже на новых
    /// параметрах, — не к старому, у которого они намертво зашиты при
    /// запуске (строка подключения, пользователь, рабочий каталог).
    #[tokio::test]
    async fn config_change_restarts_the_child_with_fresh_values() {
        let mut cfg_a = test_cfg(&["cf_load"]);
        cfg_a.current_mut().db_user = "UserA".into();
        let live = Live::new(cfg_a.clone());
        // `make_cmd` — ровно то, что делает настоящий `vrunner_command`: берёт
        // параметры из `Cfg` на момент запуска ребёнка и зашивает их туда,
        // откуда на лету их уже не поменять (здесь — переменная окружения,
        // которую фальшивый ребёнок печатает один раз при старте).
        let make_cmd = |cfg: &Cfg| {
            let mut c = child(("BRIDGE_SCRIPT_RECORD", "1"));
            c.env("BRIDGE_MARKER", cfg.current().db_user.clone());
            Ok(c)
        };
        let cmd0 = make_cmd(&cfg_a);
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        // Ждём сам маркер, а не «столько-то миллисекунд»: ребёнок здесь —
        // целый процесс, и под нагрузкой (чужая сборка рядом, CI) он не
        // укладывается в фиксированную паузу. Срок большой и один на обоих,
        // падать по нему тест будет только на настоящей поломке.
        let mut lines = tokio::io::BufReader::new(r).lines();
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert_eq!(wait_line(&mut lines, |l| l.starts_with("MARKER ")).await, "MARKER UserA");
        // Дожидаемся именно **ответа** на первый вызов: мост меняет ребёнка
        // только на праздном соединении (`in_flight == 0`), и послать второй
        // вызов раньше ответа значило бы отдать его старому ребёнку — не
        // потому что рестарт сломан, а потому что мы поторопились.
        wait_line(&mut lines, |l| l.starts_with('{') && l.contains("\"id\":1")).await;

        let mut cfg_b = live.get().1;
        cfg_b.current_mut().db_user = "UserB".into();
        live.set(cfg_b);
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert_eq!(
            wait_line(&mut lines, |l| l.starts_with("MARKER ")).await,
            "MARKER UserB",
            "второй вызов должен был дойти до ребёнка, поднятого уже на новых параметрах"
        );
        w.shutdown().await.unwrap();
    }

    /// Тот же приём, что уже проверен выше для рестарта параметров
    /// (`config_change_restarts_the_child_with_fresh_values`) и для
    /// `--access` (`rebuilding_the_command_after_the_ceiling_changes_carries_the_new_access`):
    /// смена потолка записи на живом соединении видна следующему же
    /// запросу, без переподключения агента — потому что `handle_request`
    /// читает его из `rules.live.get()` заново на каждый вызов, не из
    /// значения, захваченного при приёме соединения.
    #[tokio::test]
    async fn the_read_only_ceiling_switches_live_without_reconnecting() {
        let cfg_a = test_cfg(&["cf_load"]);
        let live = Live::new(cfg_a.clone());
        let make_cmd = |_: &Cfg| Ok(child(("BRIDGE_SCRIPT", "1")));
        let cmd0 = make_cmd(&cfg_a);
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        let mut lines = tokio::io::BufReader::new(r).lines();
        let list1 = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        w.write_all(list1).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply1 = wait_line(&mut lines, |l| l.starts_with('{') && l.contains("\"id\":1")).await;
        assert!(reply1.contains("cf_load"), "потолок «чтение-запись» — список как раньше: {reply1}");

        let cfg_b = live.get().1.with_access("read_only");
        live.set(cfg_b);
        let list2 = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        w.write_all(list2).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let reply2 = wait_line(&mut lines, |l| l.starts_with('{') && l.contains("\"id\":2")).await;
        let v: Value = serde_json::from_str(&reply2).unwrap();
        let names: Vec<&str> = v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["project_status", "project_pull", "project_push"],
            "потолок сменился без переподключения — cf_load пропал, свои git-инструменты остались: {reply2}"
        );
        w.shutdown().await.unwrap();
    }

    /// Ближайшая строка ответа моста, подходящая под условие; всё прочее
    /// пропускаем. Ждёт событие, а не «столько-то миллисекунд»: ребёнок
    /// здесь — целый процесс, и под нагрузкой (чужая сборка рядом, CI) он не
    /// укладывается в фиксированную паузу — прежние `sleep(300 мс)`/
    /// `sleep(500 мс)` и давали мигающий тест. Срок большой: падать по нему
    /// тест будет только на настоящей поломке.
    async fn wait_line(
        lines: &mut tokio::io::Lines<tokio::io::BufReader<impl tokio::io::AsyncRead + Unpin>>,
        ok: impl Fn(&str) -> bool,
    ) -> String {
        loop {
            let line = tokio::time::timeout(std::time::Duration::from_secs(20), lines.next_line())
                .await
                .expect("мост молчит дольше 20 с")
                .expect("чтение ответа моста")
                .expect("поток кончился раньше ожидаемой строки");
            if ok(&line) {
                return line;
            }
        }
    }

    /// Не половина старой и половина новой конфигурации в одном вызове:
    /// каждый ответ несёт строку подключения, пользователя и пароль из
    /// одного и того же снимка `Cfg` — то, что подставляет мост в аргументы
    /// вызова (`connection_args`), читается один раз на весь вызов.
    #[tokio::test]
    async fn config_change_never_mixes_old_and_new_into_one_calls_arguments() {
        let mut cfg_a = test_cfg(&["cf_load"]);
        cfg_a.current_mut().base_path = "C:\\Bases\\A".into();
        cfg_a.current_mut().db_user = "UserA".into();
        cfg_a.current_mut().db_password = "pwA".into();
        let mut cfg_b = test_cfg(&["cf_load"]);
        cfg_b.current_mut().base_path = "C:\\Bases\\B".into();
        cfg_b.current_mut().db_user = "UserB".into();
        cfg_b.current_mut().db_password = "pwB".into();
        let live = Live::new(cfg_a.clone());
        let make_cmd = |_: &Cfg| {
            let mut c = child(("BRIDGE_SCRIPT", "1"));
            c.env("BRIDGE_SCRIPT_ARGS", "1");
            Ok(c)
        };
        let cmd0 = make_cmd(&cfg_a);
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (r, mut w) = tokio::io::split(ours);
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        live.set(cfg_b.clone());
        w.write_all(call).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        // Правка вне плана (не из брифа задачи 5): ждём УСЛОВИЕ (два разобравшихся
        // ответа), а не СРОК. Прежний код спал фиксированные 500 мс и закрывал
        // поток — секундомер, мигавший 1 раз из 20 прогонов под `taskset -c 0,1`
        // (так гоняет CI — два ядра): на занятых ядрах дочернему процессу не
        // всегда хватало этих 500 мс на второй ответ. Смысл теста не в скорости
        // ответа, а в том, что старая и новая конфигурации не смешиваются в одном
        // вызове — щедрый предел (20 с) этого не меняет, он только не рубит
        // медленный, но верный прогон. Тот же приём, что уже лечил подобное в
        // этом проекте (STATUS 35).
        let mut lines = tokio::io::BufReader::new(r).lines();
        let mut replies: Vec<Value> = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        while replies.len() < 2 {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                panic!("не дождались двух ответов за 20 секунд: {replies:?}");
            }
            match tokio::time::timeout(remaining, lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        replies.push(v);
                    }
                }
                Ok(Ok(None)) => break, // поток закрылся раньше, чем пришли оба ответа
                Ok(Err(e)) => panic!("ошибка чтения ответа: {e}"),
                Err(_) => panic!("не дождались двух ответов за 20 секунд: {replies:?}"),
            }
        }
        w.shutdown().await.unwrap();
        assert_eq!(replies.len(), 2, "{replies:?}");
        let args_of = |reply: &Value| -> Value {
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            serde_json::from_str(text.split("args=").nth(1).unwrap()).unwrap()
        };
        let args1 = args_of(&replies[0]);
        let args2 = args_of(&replies[1]);
        let expected_a = connection_args(&cfg_a);
        let expected_b = connection_args(&cfg_b);
        assert_eq!(args1["ibconnection"], expected_a["ibconnection"]);
        assert_eq!(args1["db-user"], expected_a["db-user"]);
        assert_eq!(args1["db-pwd"], expected_a["db-pwd"]);
        assert_eq!(args2["ibconnection"], expected_b["ibconnection"]);
        assert_eq!(args2["db-user"], expected_b["db-user"]);
        assert_eq!(args2["db-pwd"], expected_b["db-pwd"]);
        // Ни строка подключения, ни пользователь одного снимка не просочились в ответ другого.
        assert_ne!(args1["ibconnection"], args2["ibconnection"], "{replies:?}");
        assert_ne!(args1["db-user"], args2["db-user"], "{replies:?}");
    }

    /// 6B, довершение: свежий ребёнок после рестарта — обычный MCP-сервер и
    /// вправе отказать первому tools/call, если до него не было initialize.
    /// Мост обязан переиграть рукопожатие сам, и агент должен получить ровно
    /// один ответ на каждый свой запрос — не два на initialize.
    #[tokio::test]
    async fn restart_replays_the_handshake_and_the_client_sees_one_reply_per_request() {
        let cfg_a = test_cfg(&["cf_load"]);
        let live = Live::new(cfg_a.clone());
        let make_cmd = |_: &Cfg| Ok(child(("BRIDGE_SCRIPT_RECORD", "1")));
        let cmd0 = make_cmd(&cfg_a);
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            Arc::new(AtomicBool::new(true)),
            test_kit(),
            me(),
        );
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, no_log(), move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (mut r, mut w) = tokio::io::split(ours);
        let mut got: Vec<u8> = Vec::new();
        w.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        w.write_all(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        // Ждём именно ответ на initialize, а не фиксированную паузу — под
        // нагрузкой полного прогона тестов спавн фиктивного ребёнка может
        // занять заметно дольше, чем в одиночном запуске.
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 1), std::time::Duration::from_secs(10)).await,
            "нет ответа на initialize: {}",
            String::from_utf8_lossy(&got)
        );

        // Смена базы — второй ребёнок на том же соединении, который самого
        // рукопожатия никогда не видел.
        let mut cfg_b = live.get().1;
        cfg_b.current_mut().base_path = "C:\\Bases\\B".into();
        live.set(cfg_b);
        w.write_all(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        // То же: рестарт (убить старого, поднять нового, переиграть
        // рукопожатие) занимает переменное время — ждём ответ, не час.
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 2), std::time::Duration::from_secs(10)).await,
            "нет ответа на tools/call: {}",
            String::from_utf8_lossy(&got)
        );
        w.shutdown().await.unwrap();
        let mut tail = Vec::new();
        let _ = r.read_to_end(&mut tail).await;
        got.extend_from_slice(&tail);

        let got = String::from_utf8_lossy(&got).into_owned();
        let replies: Vec<Value> = got.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        assert_eq!(
            replies.iter().filter(|r| r["id"] == 1).count(),
            1,
            "ровно один ответ на initialize, без дубля от нового ребёнка: {got}"
        );
        assert_eq!(replies.iter().filter(|r| r["id"] == 2).count(), 1, "ровно один ответ на tools/call: {got}");
        assert_eq!(replies.iter().find(|r| r["id"] == 2).unwrap()["result"]["content"][0]["text"], "child ran cf_load", "{got}");
        // "GOT ..." печатается на каждую строку, которую ребёнок прочитал
        // (см. __echo_child): два вхождения — рукопожатие дошло и до
        // первого, и до второго (переигранного) ребёнка.
        assert_eq!(got.matches(r#""method":"initialize""#).count(), 2, "рукопожатие должно было дойти и до нового ребёнка: {got}");
        assert_eq!(got.matches("notifications/initialized").count(), 2, "{got}");
    }

    /// Круг исправления 2 задачи 3 (проверка безопасности): понижение
    /// потолка записи не должно быть обходимо долгим вызовом. Первый вызов
    /// висит без ответа навсегда (`BRIDGE_SCRIPT_HANG` — ребёнок синхронно
    /// спит и в рамках этого теста никогда не отвечает и не читает дальше).
    /// Без фикса второй вызов, посланный под сменившимися параметрами, ушёл
    /// бы прямо этому ребёнку — тест бы просто не дождался ответа на него
    /// (спящий ребёнок его никогда не прочитает). С фиксом мост ждёт тишины
    /// ограниченный срок, не дожидается её, отвечает вызову #2 честным
    /// отказом сам и рестартует: свежий ребёнок виден по новой `MARKER`.
    ///
    /// Довершение (круг исправления 3, находка 1): после форсированного
    /// рестарта `in_flight` обязан сброситься — счётчик общий на всё
    /// СОЕДИНЕНИЕ (не на ребёнка), и без сброса одно истечение срока
    /// навсегда ломает уход в спячку на этом соединении. Отказ вызову #3
    /// агент получит в любом случае — `handle_request` сама отдельно
    /// проверяет переключатель на каждый вызов независимо от этой ветки
    /// (пустой белый список инструментов при `off`), и это не то, что
    /// здесь проверяется. Проверяется другое: без сброса счётчика внешний
    /// цикл никогда не дойдёт до `EpochEnd::Dormant`, и свежий ребёнок
    /// (`MARKER UserB`) останется висеть живым и дальше, вместо того чтобы
    /// быть отпущенным, — отсюда и слежка за строкой журнала «ребёнок
    /// освобождён», а не только за ответом агенту.
    #[tokio::test]
    async fn a_call_stuck_in_flight_cannot_keep_new_calls_on_the_stale_child() {
        let mut cfg_a = test_cfg(&["cf_load"]);
        cfg_a.current_mut().db_user = "UserA".into();
        let live = Live::new(cfg_a.clone());
        let make_cmd = |cfg: &Cfg| {
            let mut c = child(("BRIDGE_SCRIPT_HANG", "1"));
            c.env("BRIDGE_SCRIPT_RECORD", "1");
            c.env("BRIDGE_MARKER", cfg.current().db_user.clone());
            Ok(c)
        };
        let cmd0 = make_cmd(&cfg_a);
        let enabled = Arc::new(AtomicBool::new(true));
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            enabled.clone(),
            test_kit(),
            me(),
        );
        // Не `no_log()`: довершение теста (ниже) следит именно за строкой
        // журнала, которой `EpochEnd::Dormant` отмечает освобождённого
        // ребёнка — отдельно от ответа агенту, который дают независимо.
        let said: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let said2 = said.clone();
        let log: Sink = Arc::new(move |e: Event| {
            if let Event::Say(s) = e {
                said2.lock().unwrap().push(s);
            }
        });
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, log, move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (mut r, mut w) = tokio::io::split(ours);
        let mut got: Vec<u8> = Vec::new();
        assert!(
            read_until(&mut r, &mut got, |s| s.contains("MARKER UserA"), std::time::Duration::from_secs(10)).await,
            "первый ребёнок не поднялся: {}",
            String::from_utf8_lossy(&got)
        );
        let call1 = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call1).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert!(
            read_until(&mut r, &mut got, |s| s.contains("GOT") && s.contains("\"id\":1"), std::time::Duration::from_secs(10)).await,
            "первый ребёнок не увидел вызов #1: {}",
            String::from_utf8_lossy(&got)
        );
        // Параметры сменились ПОД висящим вызовом.
        let mut cfg_b = live.get().1;
        cfg_b.current_mut().db_user = "UserB".into();
        live.set(cfg_b);
        let call2 = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call2).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        let budget = GEN_SWITCH_QUIET_TIMEOUT + std::time::Duration::from_secs(10);
        assert!(
            read_until(&mut r, &mut got, |s| has_reply(s, 2), budget).await,
            "вызов #2 не получил ответа после срока ожидания тишины: {}",
            String::from_utf8_lossy(&got)
        );
        let got_s = String::from_utf8_lossy(&got).into_owned();
        let reply2: Value = got_s.lines().find_map(|l| serde_json::from_str::<Value>(l).ok().filter(|v| v["id"] == 2)).unwrap();
        assert_eq!(reply2["result"]["isError"], true, "{got_s}");
        assert!(reply2["result"]["content"][0]["text"].as_str().unwrap().contains("параметры сменились"), "{got_s}");
        assert!(
            read_until(&mut r, &mut got, |s| s.contains("MARKER UserB"), std::time::Duration::from_secs(10)).await,
            "свежий ребёнок на новых параметрах не поднялся: {}",
            String::from_utf8_lossy(&got)
        );
        // Довершение: выключаем MCP и шлём третий вызов — без сброса
        // `in_flight` после рестарта он ушёл бы свежему ребёнку как обычный
        // (и повис бы там же, тот же `HANG`), с сбросом — получает отказ
        // «MCP выключены» без ребёнка вовсе.
        enabled.store(false, Ordering::Relaxed);
        let call3 = br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call3).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        // Ответ агенту — не то, что здесь доказывается (см. докстроку): он
        // приходит независимо от этой ветки. Доказывается, что СВЕЖИЙ
        // ребёнок (`MARKER UserB`) действительно освобождён, а не повис —
        // только это и отличает сброшенный `in_flight` от застрявшего.
        let dormant_seen = {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if said.lock().unwrap().iter().any(|s| s.contains("ребёнок освобождён")) {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        assert!(dormant_seen, "ребёнок на новых параметрах должен был освободиться при выключении MCP: {:?}", said.lock().unwrap());
        w.shutdown().await.unwrap();
    }

    /// Круг исправления 3, находка 2: ветка «параметры сменились под висящим
    /// вызовом» не звала `mcp_is_off` вовсе — выключение MCP ровно в это
    /// окно ожидания тишины приводило бы к рестарту (новый ребёнок на новых
    /// параметрах) вместо спячки, хотя переключатель уже снят. Выключаем
    /// MCP сразу после второго вызова, пока первый всё ещё висит
    /// (`BRIDGE_SCRIPT_HANG`) и мост ждёт тишины — ожидаемый исход: спячка
    /// («ребёнок освобождён»), а не ребёнок на параметрах `UserB`.
    #[tokio::test]
    async fn a_pending_restart_becomes_dormant_when_mcp_is_disabled_while_waiting() {
        let mut cfg_a = test_cfg(&["cf_load"]);
        cfg_a.current_mut().db_user = "UserA".into();
        let live = Live::new(cfg_a.clone());
        let make_cmd = |cfg: &Cfg| {
            let mut c = child(("BRIDGE_SCRIPT_HANG", "1"));
            c.env("BRIDGE_SCRIPT_RECORD", "1");
            c.env("BRIDGE_MARKER", cfg.current().db_user.clone());
            Ok(c)
        };
        let cmd0 = make_cmd(&cfg_a);
        let enabled = Arc::new(AtomicBool::new(true));
        let rules = Rules::for_vrunner(
            live.clone(),
            std::path::PathBuf::new(),
            Arc::new(make_cmd),
            Arc::new(|| 0),
            enabled.clone(),
            test_kit(),
            me(),
        );
        let said: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let said2 = said.clone();
        let log: Sink = Arc::new(move |e: Event| {
            if let Event::Say(s) = e {
                said2.lock().unwrap().push(s);
            }
        });
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        tokio::spawn(pipe_jsonrpc(theirs, cmd0, rules, log, move |code, _by_us, err| {
            let _ = tx.send((code, err));
        }));
        let (mut r, mut w) = tokio::io::split(ours);
        let mut got: Vec<u8> = Vec::new();
        assert!(
            read_until(&mut r, &mut got, |s| s.contains("MARKER UserA"), std::time::Duration::from_secs(10)).await,
            "первый ребёнок не поднялся: {}",
            String::from_utf8_lossy(&got)
        );
        let call1 = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call1).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert!(
            read_until(&mut r, &mut got, |s| s.contains("GOT") && s.contains("\"id\":1"), std::time::Duration::from_secs(10)).await,
            "первый ребёнок не увидел вызов #1: {}",
            String::from_utf8_lossy(&got)
        );
        let mut cfg_b = live.get().1;
        cfg_b.current_mut().db_user = "UserB".into();
        live.set(cfg_b);
        let call2 = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cf_load","arguments":{}}}"#;
        w.write_all(call2).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        // Выключаем MCP, пока мост всё ещё ждёт тишины (окно до
        // `GEN_SWITCH_QUIET_TIMEOUT`) — без проверки в этой ветке по
        // истечении срока поднялся бы НОВЫЙ ребёнок на параметрах `UserB`,
        // хотя переключатель уже снят.
        enabled.store(false, Ordering::Relaxed);
        let budget = GEN_SWITCH_QUIET_TIMEOUT + std::time::Duration::from_secs(10);
        let dormant_seen = {
            let deadline = std::time::Instant::now() + budget;
            loop {
                if said.lock().unwrap().iter().any(|s| s.contains("ребёнок освобождён")) {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        assert!(dormant_seen, "мост должен был уйти в спячку, а не рестартовать: {:?}", said.lock().unwrap());
        assert!(
            !String::from_utf8_lossy(&got).contains("MARKER UserB"),
            "ребёнок на новых параметрах не должен был подняться, пока MCP выключены: {}",
            String::from_utf8_lossy(&got)
        );
        w.shutdown().await.unwrap();
    }

    /// `wait_for_quiet` в изоляции: три исхода.
    #[tokio::test]
    async fn wait_for_quiet_returns_once_in_flight_drops_before_the_deadline() {
        let in_flight = Arc::new(AtomicU64::new(1));
        let probe = in_flight.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            dec_in_flight(&probe);
        });
        let (_ours, mut theirs) = tokio::io::duplex(64);
        let mut buf = [0u8; 64];
        let mut f = Framer::new();
        let mut pending_frames = std::collections::VecDeque::new();
        let outcome =
            wait_for_quiet(&mut theirs, &mut buf, &mut f, &mut pending_frames, &in_flight, std::time::Duration::from_secs(5)).await;
        assert_eq!(outcome, Quiet::Reached);
    }

    #[tokio::test]
    async fn wait_for_quiet_times_out_when_the_call_never_finishes() {
        let in_flight = Arc::new(AtomicU64::new(1)); // никогда не снимается в этом тесте
        let (_ours, mut theirs) = tokio::io::duplex(64);
        let mut buf = [0u8; 64];
        let mut f = Framer::new();
        let mut pending_frames = std::collections::VecDeque::new();
        let t0 = std::time::Instant::now();
        let outcome =
            wait_for_quiet(&mut theirs, &mut buf, &mut f, &mut pending_frames, &in_flight, std::time::Duration::from_millis(80)).await;
        assert_eq!(outcome, Quiet::TimedOut);
        assert!(t0.elapsed() < std::time::Duration::from_secs(2), "предел ожидания — не настоящий час");
    }

    /// Пока ждём тишины, поток агента не бросаем читать: строка, пришедшая
    /// в этом окне, обязана остаться в очереди, не потеряться.
    #[tokio::test]
    async fn wait_for_quiet_keeps_reading_the_agent_without_losing_frames() {
        let in_flight = Arc::new(AtomicU64::new(1));
        let (mut ours, mut theirs) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            ours.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n").await.unwrap();
            // Не закрывать `ours` до конца проверки — иначе её дроп шлёт EOF
            // раньше, чем успеет истечь срок ожидания, и тест ловит не то,
            // что проверяет.
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        });
        let mut buf = [0u8; 256];
        let mut f = Framer::new();
        let mut pending_frames = std::collections::VecDeque::new();
        let outcome =
            wait_for_quiet(&mut theirs, &mut buf, &mut f, &mut pending_frames, &in_flight, std::time::Duration::from_millis(150)).await;
        assert_eq!(outcome, Quiet::TimedOut);
        assert_eq!(pending_frames.len(), 1, "кадр, пришедший во время ожидания, не должен потеряться");
    }

    #[tokio::test]
    async fn a_dead_web_server_is_reported_not_swallowed() {
        // Порт держим привязанным и НЕ слушающим: ядро отвергает соединение
        // (`ECONNREFUSED`), а отдать порт кому-то ещё не может — ни соседнему
        // тесту, ни чужому процессу. Прежде тест брал эфемерный порт и
        // отпускал его, считая «мёртвым»: в параллельном прогоне его успевали
        // занять, соединение удавалось, и тест падал на пустом месте.
        let dead = tokio::net::TcpSocket::new_v4().unwrap();
        dead.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let port = dead.local_addr().unwrap().port();
        let (_ours, theirs) = tokio::io::duplex(64);
        let r = pipe_tcp(theirs, port, "публикация базы не поднята").await;
        assert!(r.is_err(), "connect to a closed port must be an error");
        let why = r.unwrap_err();
        assert!(why.contains(&port.to_string()), "{why}");
        assert!(why.contains("публикация базы не поднята"), "совет вызывающего обязан дойти до человека: {why}");
    }

    /// Та же труба, но вторым её вызывающим: поток подкоманды `mcp` при базе на той стороне (`ops_host::run_mcp`). Совет здесь
    /// ДРУГОЙ — включить доступ к 1С, а не поднимать публикацию, — и сторож стоит именно на этом: один копировщик, слова по
    /// вызывающему. Прежде труба знала один совет на всех, и второму вызывающему она соврала бы про публикацию.
    #[tokio::test]
    async fn the_mcp_road_to_a_dead_local_port_advises_turning_access_on() {
        let dead = tokio::net::TcpSocket::new_v4().unwrap();
        dead.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let port = dead.local_addr().unwrap().port();
        let (_ours, theirs) = tokio::io::duplex(64);
        let why = pipe_tcp(theirs, port, crate::ops_host::NO_LOCAL_ACCESS).await.expect_err("мёртвый порт — отказ, а не тишина");
        assert!(why.contains(&port.to_string()), "{why}");
        assert!(why.contains("доступ к 1С здесь не включён"), "{why}");
    }

    /// **Пустой список инструментов невыразим.** У моста без своих инструментов (777N, `mcp-1c`) `tools/list` отвечается ОШИБКОЙ
    /// с причиной, а не успешным ответом с нулём инструментов: человек, читающий «connected, 0 tools», заключает, что продукт не
    /// умеет ничего (замер живого агента `pi` 25.11, 0 инструментов при девяти у здоровой базовой стороны).
    ///
    /// У моста со своими (778N, `vrunner-mcp`) список остаётся списком — он непуст всегда, в нём как минимум наши три.
    #[test]
    fn a_bridge_with_no_child_answers_tools_list_with_words_not_an_empty_list() {
        let list = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let said = not_running("mcp-1c", "публикация базы ещё не поднята");

        let out = degraded_reply(list, false, &said).expect("ответ обязателен");
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert!(v.get("result").is_none(), "успешного ответа тут быть не должно: {v}");
        let message = v.pointer("/error/message").and_then(Value::as_str).expect("слова причины: {v}");
        assert_eq!(message, said, "агент обязан прочитать ту же причину, что человек в журнале");

        let ours: Value = serde_json::from_slice(&degraded_reply(list, true, &said).unwrap()).unwrap();
        let tools = ours.pointer("/result/tools").and_then(Value::as_array).expect("у 778N список: {ours}");
        assert!(!tools.is_empty(), "свои инструменты есть всегда — список не бывает пустым");
    }

    /// Труба, которой вести вызов некуда (`peer::pipe_calls`: партнёра нет, связь не держится): агент получает СЛОВА на каждый
    /// запрос — и на `tools/list`, и на `tools/call`, — а не разорванное соединение. До 25.11 поток просто ронялся, и причина,
    /// названная в журнале, до агента не доходила вовсе.
    #[tokio::test]
    async fn a_pipe_with_nowhere_to_lead_says_the_reason_to_the_agent() {
        let said = "Вызов агента некуда вести: связь с той стороной сейчас не держится.";
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let refuser = tokio::spawn(async move { refuse_calls(theirs, said).await });
        let (r, mut w) = tokio::io::split(ours);
        w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n").await.unwrap();
        w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"cf_load\"}}\n").await.unwrap();
        let mut lines = tokio::io::BufReader::new(r).lines();
        let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().expect("ответ на список")).unwrap();
        assert_eq!(first.pointer("/error/message").and_then(Value::as_str), Some(said), "{first}");
        let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().expect("ответ на вызов")).unwrap();
        assert_eq!(second.pointer("/result/content/0/text").and_then(Value::as_str), Some(said), "{second}");
        assert_eq!(second.pointer("/result/isError").and_then(Value::as_bool), Some(true), "{second}");
        drop(w);
        drop(lines);
        refuser.await.unwrap();
    }

    #[tokio::test]
    async fn tcp_side_is_a_plain_relay() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut b = [0u8; 5];
            s.read_exact(&mut b).await.unwrap();
            s.write_all(b"pong!").await.unwrap();
        });
        let (ours, theirs) = tokio::io::duplex(1024);
        tokio::spawn(async move { pipe_tcp(theirs, port, "публикация базы не поднята").await });
        let (mut r, mut w) = tokio::io::split(ours);
        w.write_all(b"ping!").await.unwrap();
        let mut b = [0u8; 5];
        r.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"pong!");
    }
}
