//! Сторожи устройства состояния: на них опираются переезды остальных групп.
//!
//! Их двое. Один следит за СОСТАВОМ глобала — переехавшее поле из `Ui`
//! исчезает; второй за тем, ЧЕМ приходит кадр — целым окном его больше не
//! просят нигде.

/// Поле, переехавшее в сущность, из глобала ИСЧЕЗАЕТ.
///
/// Две копии одного состояния расходятся молча: пишут в одну, читают другую,
/// и выглядит это как «иногда не обновляется». Сторож читает объявления
/// сущностей состояния в этом каталоге и объявление `Ui` в `gui/mod.rs` и
/// падает на имени, которое стоит и там, и там.
///
/// **Список имён ведётся не руками, а выводится из кода** (закон этого дома:
/// две меры на один вопрос — разряд дефектов, а не подстраховка). Так и
/// вышло: задача 3 завела `pub struct LinkData` с полем `bind_failed`, и
/// сторож покраснел сам — сразу всеми двенадцатью именами, ещё до переезда, —
/// без единой правки в этом файле. Пока группа не переехала, он и обязан
/// краснеть; зелен он только тогда, когда в `Ui` этих полей больше нет.
///
/// **Границу тела тестов режем по объявлению модуля (`mod tests {`), а НЕ по
/// `#[cfg(test)]`**: тем признаком в этом крейте помечены и тест-хелперы в
/// середине продукта, и на этом здесь уже обжигались — сторож словаря в
/// `panel.rs` резал по нему больше двадцати файлов не там, где думал
/// (`ops_host.rs` читался до 305-й строки из 4238).
///
/// Имена сверяются по ОБЪЯВЛЕНИЮ поля (`pub <имя>:`), а не по вхождению
/// слова: доводы полей рядом написаны словами, и «`log`» в пояснении про файл
/// `1c-connect.log` виновным не делает никого.
#[test]
fn moved_fields_are_gone_from_the_global() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    // Дерева исходников рядом с бинарником прогона может не быть вовсе
    // (прогон копией, без репозитория): сторожить тогда нечего, и падать
    // паникой не за что — тот же довод, что у сторожа словаря в `panel.rs`.
    if !src.is_dir() {
        return;
    }

    // Поля всех сущностей состояния — то, что уже переехало.
    let mut moved: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(src.join("gui/state")).expect("каталог сущностей состояния читается") {
        let path = entry.expect("запись каталога").path();
        // Файл с одними тестами — тело тестов целиком: объявление (`mod tests;`) стоит не в нём, а у соседа.
        if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("файл сущности читается");
        let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
        for body in struct_bodies(product) {
            moved.extend(fields_in_body(body));
        }
    }

    let text = std::fs::read_to_string(src.join("gui/mod.rs")).expect("исходник `gui/mod.rs` читается");
    let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
    let still: Vec<String> = fields_in_body(struct_body(product, "Ui").expect("объявление `pub struct Ui` на месте"));

    let guilty: Vec<&String> = moved.iter().filter(|name| still.contains(name)).collect();
    assert!(
        guilty.is_empty(),
        "эти поля уехали в сущность состояния и в `Ui` остаться не могли — две копии одного состояния расходятся молча: {guilty:?}"
    );
}

/// Сторож выше сверяет два списка, и пока сущностей состояния нет, один из
/// них пуст — то есть сторож зелен, ничего не прочитав. Этот проверяет, что
/// читать он УМЕЕТ: срез `Ui` действительно вырезан и поля из него разобраны.
/// Без него молчание сторожа не отличить от сломанного разбора — и переезд
/// задачи 3 уехал бы при зелёном прогоне.
///
/// Сверяется по полям, которые НИКУДА не переезжают в эту фазу (`kit`, `cfg`,
/// `tx`), — иначе проверка требовала бы правки от каждой следующей группы.
/// Прежде третьим в списке стоял `tab`, и он как раз переехал (задача 6).
///
/// `cfg` здесь — не «ручка»: настройки РИСУЮТСЯ, сущности у них нет, и это
/// названный долг, а не свойство (`state/mod.rs`, там дороги правки и сосед,
/// приносящий им кадр). В этом стороже он стоит затем, что переезд его —
/// отдельная работа, и до неё поле никуда не денется.
#[test]
fn the_guard_can_read_the_declaration_it_watches() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    if !src.is_dir() {
        return;
    }
    let text = std::fs::read_to_string(src.join("gui/mod.rs")).expect("исходник `gui/mod.rs` читается");
    let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
    let fields = fields_in_body(struct_body(product, "Ui").expect("объявление `pub struct Ui` на месте"));
    for name in ["kit", "cfg", "tx"] {
        assert!(fields.contains(&name.to_string()), "поле `{name}` в срезе `Ui` не найдено — разбор объявления сломан: {fields:?}");
    }
    // И ничего ЛИШНЕГО: поле соседнего объявления в срез попасть не должно,
    // иначе сторож краснел бы на чужом совпадении имён. Сосед взят
    // НАСТОЯЩИЙ — `pub struct Running` стоит в том же файле ниже `Ui`, и
    // `stale_noted` его поле и больше ничьё; сломай границу среза (`struct_body`
    // режет по закрывающей скобке в нулевой колонке), и оно приедет сюда
    // вместе с остальным хвостом файла.
    //
    // Прежде здесь стояло `stamp`, которого в `gui/mod.rs` нет вовсе — поле это
    // живёт у `Stamped` в `gui/log.rs`, — и утверждение было зелено при ЛЮБОМ
    // разборе: сторож обещал проверку границы среза, которой не делал (находка
    // широкого ревью ветки).
    assert!(!fields.contains(&"stale_noted".to_string()), "в срез `Ui` затесалось поле соседнего объявления: {fields:?}");
}

/// Поля, которыми такт решал про перерисовку, из `Ui` УШЛИ — и не возвращаются.
///
/// Ни одно из двух никуда не переехало: `dirty` («пришли новые фаза или
/// заметка») и `redraw_at` («когда такт рисовал в последний раз») были
/// бухгалтерией ОДНОГО устройства — опроса, решавшего, не пора ли
/// перерисовать окно целиком. Устройства больше нет (`tick`, задача 6), а
/// сторож выше их не поймал бы: он сверяет глобал с полями СУЩНОСТЕЙ, а в
/// сущностях этих имён нет и быть не должно.
///
/// Почему именем, а не «на глаз»: поле, заведённое заново, вернёт и опрос —
/// кто-то напишет `ui.dirty = true` и будет ждать, что это само доедет до
/// экрана. Доезжать теперь нечем, и это обязано падать сборкой или пробой, а
/// не молчать.
#[test]
fn the_redraw_bookkeeping_is_gone_from_the_global() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    if !src.is_dir() {
        return;
    }
    let text = std::fs::read_to_string(src.join("gui/mod.rs")).expect("исходник `gui/mod.rs` читается");
    let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
    let fields = fields_in_body(struct_body(product, "Ui").expect("объявление `pub struct Ui` на месте"));
    for name in ["dirty", "redraw_at"] {
        assert!(
            !fields.contains(&name.to_string()),
            "поле `{name}` вернулось в `Ui`: опроса, который его читал, больше нет, и на экран оно само не доедет: {fields:?}"
        );
    }
}

/// В продукте нет ни одного `refresh_windows`.
///
/// **Устройство, которое держится только договорённостью, через месяц снова
/// станет кувалдой.** Перерисовка всего окна была в этом крейте не приёмом, а
/// привычкой: 55 вызовов против 7 `cx.notify()` — глобал о своей перемене
/// окно известить не мог вовсе (`state/mod.rs`, там весь довод). Состояние
/// уехало в сущности, кадр приезжает за своей переменой, и единственное, что
/// мешает всему этому вернуться, — вот эта проба.
///
/// Читает `src/**` — ВЕСЬ крейт, а не одно окно: мера фазы назначена по всему
/// `src`, и сторож обязан стеречь ровно то, что ею объявлено (находка широкого
/// ревью ветки: обход кончался на `src/gui`). Режет по объявлению `mod tests {`, а НЕ по
/// `#[cfg(test)]`: тем признаком в этом крейте помечены и тест-хелперы в
/// середине продукта, и на этом здесь уже обжигались (довод — у сторожа
/// словаря в `panel.rs`). Пояснения (строка начинается с `//`) нарочно не
/// читаются: рассказывать, почему вызова больше нет, — можно и нужно.
///
/// Виновных называет ПОИМЁННО, с файлом и строкой: сторож, сказавший «где-то
/// есть», заставил бы искать то, что он уже нашёл.
#[test]
fn the_window_is_never_refreshed_wholesale() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    // Дерева исходников рядом с бинарником прогона может не быть вовсе: тот же
    // довод, что у сторожа состава выше.
    if !src.is_dir() {
        return;
    }
    let mut guilty: Vec<String> = Vec::new();
    let mut folders = vec![src];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("каталог исходников читается") {
            let path = entry.expect("запись каталога").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            // Файл с одними тестами — тело тестов целиком: объявление
            // (`mod tests;`) стоит не в нём, а у соседа.
            if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("файл исходника читается");
            let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
            for (n, line) in product.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                if trimmed.contains("refresh_windows") {
                    guilty.push(format!("{}:{}: {trimmed}", path.display(), n + 1));
                }
            }
        }
    }
    assert!(
        guilty.is_empty(),
        "окно перерисовывается целиком — а кадр просят за СВОЮ перемену, у своей сущности ({} мест): {guilty:#?}",
        guilty.len()
    );
}

/// Тело объявления `pub struct <name> {` — от открывающей скобки до
/// закрывающей, что стоит в НУЛЕВОЙ колонке: поля и их доводы внутри идут с
/// отступом, а вложенных объявлений ни в одной из этих структур нет.
#[cfg(test)]
fn struct_body<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let after_head = text.split_once(&format!("pub struct {name} {{"))?.1;
    Some(after_head.split_once("\n}").map_or(after_head, |(inside, _)| inside))
}

/// Тела ВСЕХ объявлений структур в куске исходника — тем же разрезом, что
/// `struct_body` выше: сущностей состояния в одном файле может оказаться
/// несколько, и перечислять их имена руками значило бы завести второй список.
#[cfg(test)]
fn struct_bodies(text: &str) -> Vec<&str> {
    text.split("pub struct ")
        .skip(1)
        .filter_map(|tail| tail.split_once(" {\n"))
        .map(|(_, body)| body.split_once("\n}").map_or(body, |(inside, _)| inside))
        .collect()
}

/// Имена `pub`-полей в теле объявления. Пояснения (строка начинается с `//`)
/// нарочно не читаются: доводы полей рядом написаны словами, и «`log`» в
/// рассказе про файл `1c-connect.log` виновным не делает никого.
#[cfg(test)]
fn fields_in_body(body: &str) -> Vec<String> {
    body.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.strip_prefix("pub ").and_then(|rest| rest.split_once(':')).map(|(field, _)| field))
        .filter(|field| !field.is_empty() && field.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .map(str::to_string)
        .collect()
}
