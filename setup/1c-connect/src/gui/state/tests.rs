//! Сторож состава глобала: на него опираются переезды остальных групп.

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
/// Сверяется по полям, которые НИКУДА не переезжают (`kit`, `cfg`, `tab`), —
/// иначе проверка требовала бы правки от каждой следующей группы.
#[test]
fn the_guard_can_read_the_declaration_it_watches() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    if !src.is_dir() {
        return;
    }
    let text = std::fs::read_to_string(src.join("gui/mod.rs")).expect("исходник `gui/mod.rs` читается");
    let product = text.split_once("mod tests {").map_or(text.as_str(), |(before, _)| before);
    let fields = fields_in_body(struct_body(product, "Ui").expect("объявление `pub struct Ui` на месте"));
    for name in ["kit", "cfg", "tab"] {
        assert!(fields.contains(&name.to_string()), "поле `{name}` в срезе `Ui` не найдено — разбор объявления сломан: {fields:?}");
    }
    // И ничего ЛИШНЕГО: поле соседнего объявления (`pub struct Panel` ниже по
    // файлу? — его там нет, зато есть `Stamped`, `Running` и прочие) в срез
    // попасть не должно, иначе сторож краснел бы на чужом совпадении имён.
    assert!(!fields.contains(&"stamp".to_string()), "в срез `Ui` затесалось поле соседнего объявления: {fields:?}");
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
