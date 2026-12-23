# Восемь доработок okta-ui — план работ

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Довести okta-ui до того, чем его возьмёт переосмысленное окно 1c-connect: настраиваемая палитра, свич на чипе, намеренный режим «панель поверх», компоновка с вкладками в шапке, проза в `Rows`, правимый заголовок панели и два вида диалога.

**Architecture:** Ящик — библиотека органов на GPUI. Работа идёт по его же обычаю: чистая арифметика получает пробу внутри модуля, остальное стерегут пробы в `tests/`, читающие исходники и файл темы. Органы отрисовкой не проверяются. Палитра идёт первой: без неё цвет приложению некуда положить.

**Tech Stack:** Rust, `gpui-pre 0.3.9`, `gpui-component 0.7.3`, репозиторий `C:\dev\okta-ui` (github.com/metalmon/okta-ui).

**Spec:** `docs/superpowers/specs/2026-12-23-okta-ui-changes.md`

## Global Constraints

- **Цвет числом в органе не называется.** `rgb(0x…)`, `rgba(0x…)`, `hsla(…)` запрещены; цвет берётся у `cx.theme()`. Сторож — `tests/colours_come_from_the_theme.rs`.
- **Орган правил приложения не знает.** Показывает положение, которое ему дали, и сообщает о нажатии. Сам себя не переключает.
- **Ломающие правки едут версией `v0.3.0`.** `volt-window` остаётся на своём теге и в этой работе не трогается.
- **Тонкий знак и заливка — разные токены.** Признак фокуса и тонкая метка держат 3:1 против своей подложки; заливка наведения порогом не меряется.
- **Панель не прокручивается:** содержимое умещается целиком.
- **Числа — из чертежа.** Ширины, высоты и отбивки берутся из уже записанных в `theme.rs` (`size::*`, `height::*`) или из замысла; новых на глаз не заводится.

## Review Focus

1. **Наложение с неизвестным ключом** — опечатка в имени цвета: разбор молча проглотит её, и человек будет искать, почему цвет не поменялся. Нужен отказ со словами. → задача 1.
2. **Наложение только одной половины** — файл задаёт светлую, а тёмная не названа вовсе: вторая половина обязана остаться ящиковой, а не обнулиться. → задача 1.
3. **Чип со свичем и шевроном разом** — оба просятся к правому краю; орган обязан решить это сам, а не класть их друг на друга. → задача 2.
4. **Очень длинное имя в правке заголовка** — поле ростом с заголовок не должно выталкивать ✓ и ✕ за край панели. → задача 6.
5. **Вторая заявка при живом вопросе** — закон окна требует назвать её строкой внутри первого вопроса, а не открыть второй. → задача 7.

---

### Task 1: Палитра принимает наложение

**Files:**
- Modify: `src/theme.rs` (функция `install`, около строки 73)
- Test: `src/theme.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces: `pub fn install(cx: &mut App) -> Result<(), String>` — прежнее поведение, умолчания ящика; `pub fn install_with(cx: &mut App, overlay: Option<&str>) -> Result<(), String>` — то же плюс наложение из строки JSON.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn an_overlay_changes_only_what_it_names() {
    let set = overlay_onto(THEME_JSON, r##"{"themes":[{"name":"Okta Light","mode":"light","colors":{"primary.background":"#FACC1F"}}]}"##).unwrap();
    let light = &set.themes[LIGHT];
    assert_eq!(light.colors.primary.as_deref(), Some("#FACC1F"), "названное берётся из наложения");
    assert_eq!(light.colors.background.as_deref(), Some("#F5F2EE"), "неназванное остаётся ящиковым");
}

#[test]
fn an_overlay_of_one_half_leaves_the_other_whole() {
    let set = overlay_onto(THEME_JSON, r##"{"themes":[{"name":"Okta Light","mode":"light","colors":{"primary.background":"#FACC1F"}}]}"##).unwrap();
    assert_eq!(set.themes[DARK].colors.background.as_deref(), Some("#1B1816"), "тёмную половину наложение не называло");
}

#[test]
fn an_unknown_key_is_refused_with_words() {
    let err = overlay_onto(THEME_JSON, r##"{"themes":[{"name":"Okta Light","mode":"light","colors":{"primery.background":"#FACC1F"}}]}"##).unwrap_err();
    assert!(err.contains("primery.background"), "отказ называет ключ: {err}");
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 overlay`
Expected: FAIL, `overlay_onto` не объявлена.

- [ ] **Step 3: Реализовать `fn overlay_onto(base: &str, extra: &str) -> Result<ThemeSet, String>` в `src/theme.rs`**

Разбирает обе строки в `ThemeSet`, сводит по имени половины: поля `Option` наложения, где `Some`, затирают базовые. Неизвестный ключ ловится `serde` с `deny_unknown_fields` на обёртке разбора наложения — иначе опечатка проглатывается молча.

- [ ] **Step 4: Реализовать `install_with`, а `install` свести к `install_with(cx, None)`**

Порядок внутри `install_with` сохраняется прежний: палитра ставится ДО возврата отказа шрифтов (довод в докстроке `install`).

- [ ] **Step 5: Прогнать все пробы**

Run: `cargo test -j 2`
Expected: PASS, 17 проб.

- [ ] **Step 6: Коммит**

```bash
git add src/theme.rs
git commit -m "Палитра принимает наложение: приложение везёт отличия, а не шестьдесят цветов"
```

---

### Task 2: Свич на чипе

**Files:**
- Modify: `src/chip.rs`
- Modify: `src/theme.rs` (константы полоза в `mod height`)
- Test: `src/chip.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `theme::height::GLYPH_BOX` (30) — коробка у правого края.
- Produces: `Chip::switch(self, on: bool) -> Self`, `Chip::on_switch(self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self`.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn a_chip_has_no_switch_until_asked() {
    assert!(Chip::new("c", "Бухгалтерия").switch.is_none());
}

#[test]
fn the_switch_keeps_what_it_was_given() {
    assert_eq!(Chip::new("c", "Бухгалтерия").switch(true).switch, Some(true));
    assert_eq!(Chip::new("c", "Бухгалтерия").switch(false).switch, Some(false));
}

#[test]
fn the_switch_and_the_chevron_do_not_share_the_right_edge() {
    let without = Chip::new("c", "Бухгалтерия").chevron(true).on_click(|_, _, _| {});
    assert!(without.shows_chevron(), "без свича шеврон рисуется — иначе проба ничего не проверяет");
    let with_switch = Chip::new("c", "Бухгалтерия").chevron(true).on_click(|_, _, _| {}).switch(true);
    assert!(!with_switch.shows_chevron(), "место справа занял свич");
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 chip`
Expected: FAIL, поля `switch` нет.

- [ ] **Step 3: Завести в `theme::height` размеры полоза**

`SWITCH_W: Pixels = px(32.)`, `SWITCH_H: Pixels = px(18.)`, `SWITCH_THUMB: Pixels = px(14.)`, `SWITCH_PAD: Pixels = px(2.)`. Докстрокой назвать правило: `THUMB + 2 * PAD == SWITCH_H`.

- [ ] **Step 4: Реализовать `switch`, `on_switch` и `fn shows_chevron(&self) -> bool` в `src/chip.rs`**

`shows_chevron` — одна мера на показ и на пробу: шеврон рисуется, только когда он попрошен, чип нажимаем и свича нет. Отрисовка зовёт её же.

Полоз: подложка `t.slider` у включённого, `t.border` у выключенного, кругляш `t.slider_thumb`. Своего состояния орган не держит — рисует `switch`, а нажатие отдаёт в `on_switch`.

- [ ] **Step 5: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 6: Коммит**

```bash
git add src/chip.rs src/theme.rs
git commit -m "Свич на чипе: орган показывает положение и отдаёт нажатие"
```

---

### Task 3: Намеренный режим «панель поверх»

**Files:**
- Modify: `src/shell.rs` (`layout`, около строки 136)
- Test: `src/shell.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `Layout { panel, reserve, floats, .. }` из задачи-предшественницы нет — поле уже есть.
- Produces: `pub enum PanelMode { Fitted, Over }`; `pub fn layout_with(viewport: f32, rail: Option<f32>, panel: Option<f32>, mode: PanelMode) -> Layout`; `layout` сводится к `layout_with(.., PanelMode::Fitted)`.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn over_mode_floats_even_when_the_panel_would_fit() {
    let r = layout_with(1440., None, Some(400.), PanelMode::Over);
    assert!(r.floats, "режим выбран, а не вынужден");
    assert_eq!(r.reserve, 0., "середина держит всю ширину");
}

#[test]
fn fitted_mode_is_what_layout_did_before() {
    assert_eq!(layout_with(1440., Some(RAIL), Some(338.), PanelMode::Fitted), layout(1440., Some(RAIL), Some(338.)));
}

#[test]
fn over_mode_still_clamps_the_panel_to_the_viewport() {
    let r = layout_with(560., None, Some(400.), PanelMode::Over);
    assert!(r.panel.unwrap() <= 560. - PANEL_INSET);
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 shell`
Expected: FAIL, `PanelMode` не объявлен.

- [ ] **Step 3: Реализовать `PanelMode` и `layout_with` в `src/shell.rs`**

`floats = match mode { Over => has_panel, Fitted => has_panel && !panel_fits(..) }`. Остальное — как есть. `Layout` получает `#[derive(PartialEq, Debug)]`, если их нет: вторая проба сравнивает целиком.

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/shell.rs
git commit -m "Панель ложится поверх по решению, а не по нехватке ширины"
```

---

### Task 4: Компоновка с вкладками в полосе заголовка

**Files:**
- Modify: `src/shell.rs`
- Test: `src/shell.rs`

**Interfaces:**
- Consumes: `PanelMode` из задачи 3; `theme::height::TITLE_BAR` (44).
- Produces: `Layout` получает два поля — `pub head: f32` (высота полосы заголовка) и `pub panel_top: f32` (верх панели, отсчитанный от неё).

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn without_a_rail_the_head_carries_the_tabs() {
    let r = layout_with(680., None, Some(400.), PanelMode::Over);
    assert_eq!(r.head, 44., "полоса заголовка — height::TITLE_BAR");
}

#[test]
fn the_panel_starts_below_the_head() {
    let r = layout_with(680., None, Some(400.), PanelMode::Over);
    assert!(r.panel_top >= r.head, "верх панели не залезает на полосу заголовка");
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 shell`
Expected: FAIL, поля `head` нет.

- [ ] **Step 3: Добавить `head` и `panel_top` в `Layout` и считать их в `layout_with`**

`head = TITLE_BAR` всегда; `panel_top = head + PANEL_TOP_INSET`, где `PANEL_TOP_INSET: f32 = 16.` — отбивка, при которой содержимое середины и верх панели начинаются на одной линии (замысел окна, раздел «Панель»).

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/shell.rs
git commit -m "Вкладки в полосе заголовка: вторая компоновка оболочки"
```

---

### Task 5: Прозаическое значение в `Rows`

**Files:**
- Modify: `src/rows.rs`
- Test: `src/rows.rs`

**Interfaces:**
- Produces: `Row::prose(self, prose: bool) -> Self`.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn a_value_is_monospaced_unless_told_otherwise() {
    assert!(!Row::new("Порт").value("8081").prose);
}

#[test]
fn prose_turns_the_mono_off() {
    assert!(Row::new("Это соединение").value("принимаю подключения").prose(true).prose);
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 rows`
Expected: FAIL, поля `prose` нет.

- [ ] **Step 3: Реализовать `prose` в `src/rows.rs`**

При `prose` значение идёт начертанием набора — моноширинный не ставится — и переносится по словам. **Кегль не меняется:** `size::NOTE` у значения держится на роли второй половины пары, а не на начертании. Так же он стоит у подписи карточки (`card.rs`) и подзаголовка панели (`panel.rs`), где моноширинного нет вовсе; при `wrap` — `max_w(relative(0.55))`, как сейчас. Докстрокой назвать: моноширинный остаётся путям, ключам и числам — ради чего он и заведён.

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/rows.rs
git commit -m "Проза в Rows: моноширинный остаётся путям, ключам и числам"
```

---

### Task 6: Правимый заголовок панели

**Files:**
- Modify: `src/panel.rs`
- Test: `src/panel.rs`

**Interfaces:**
- Produces: `Panel::on_rename(self, handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self`; `Panel::renaming(self, renaming: bool) -> Self`; `fn shows_pencil(&self) -> bool`; `fn shows_head_buttons(&self) -> bool`; `fn name_field_shrinks(&self) -> bool`; `pub enum KeyAnswer { Accept, Cancel, NotMine }`; `fn key(&self, k: Keystroke) -> KeyAnswer`.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn the_pencil_appears_only_where_renaming_is_possible() {
    assert!(!Panel::new("Соединение 1").shows_pencil());
    assert!(Panel::new("Соединение 1").on_rename(|_, _, _| {}).shows_pencil());
}

#[test]
fn renaming_takes_the_menu_and_the_close_away() {
    let p = Panel::new("Соединение 1").on_rename(|_, _, _| {}).renaming(true);
    assert!(!p.shows_head_buttons(), "закрыть панель во время правки значит потерять правку молча");
}

#[test]
fn a_long_name_does_not_push_the_marks_out() {
    let p = Panel::new("Очень длинное имя соединения, которое владелец завёл сам").on_rename(|_, _, _| {}).renaming(true);
    assert!(p.name_field_shrinks(), "поле жмётся, ✓ и ✕ остаются на месте");
}

#[test]
fn the_keys_answer_only_while_renaming() {
    let idle = Panel::new("Соединение 1").on_rename(|_, _, _| {});
    assert_eq!(idle.key(Keystroke::parse("escape").unwrap()), KeyAnswer::NotMine,
               "в покое Esc панели не принадлежит — окно прячет его сам");
    let editing = idle.renaming(true);
    assert_eq!(editing.key(Keystroke::parse("escape").unwrap()), KeyAnswer::Cancel);
    assert_eq!(editing.key(Keystroke::parse("enter").unwrap()), KeyAnswer::Accept);
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 panel`
Expected: FAIL, методов нет.

- [ ] **Step 3: Реализовать три состояния заголовка в `src/panel.rs`**

Покой — заголовок как есть. Наведение — значок правки сразу за именем (место под него занято всегда, иначе заголовок прыгает). Правка — поле ростом с заголовок и его же кеглем (`size::PANEL`), справа ✓ и ✕.

`shows_head_buttons` — одна мера на показ и на пробу: `menu` и `on_close` рисуются, только когда не `renaming`. `name_field_shrinks` отдаёт `flex_1().min_w_0()` у поля — то, чем ✓ и ✕ удерживаются у края.

`key` отвечает `NotMine`, пока правки нет: Esc в окне уже занят — прячет окно, — и два смысла на одной клавише разводятся здесь, а не у зовущего.

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/panel.rs
git commit -m "Правимый заголовок панели: покой, наведение, правка"
```

---

### Task 7: Важный вопрос — экран на всё окно

**Files:**
- Create: `src/ask.rs`
- Modify: `src/lib.rs` (`pub mod ask;`, `pub use ask::{Ask, Side};`)
- Test: `src/ask.rs`

**Interfaces:**
- Produces: `Ask::new(said: impl Into<SharedString>)`, `.side(Side)` дважды, `.toward(Toward)`, `.rights(..)`, `.deadline(..)`, `.queued(usize)`, `.on_deny(..)`, `.on_allow(..)`; `pub struct Side { who: Option<SharedString>, print: SharedString, said_name: Option<SharedString>, thing: SharedString }` с методом `fn lines(&self) -> Vec<String>`; `pub enum Toward { Base, Agents }` — куда смотрит стрелка; `fn queue_line(&self) -> Option<SharedString>`.

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn the_print_stands_above_the_self_name() {
    let lines = Side { who: Some("Тот компьютер".into()), print: "7f3a c91b".into(),
                       said_name: Some("Ноутбук Петрова".into()), thing: "Агенты".into() }.lines();
    assert_eq!(lines[0], "7f3a c91b", "проверенное выше сочинённого — это защита, а не вёрстка");
    assert_eq!(lines[1], "«Ноутбук Петрова»", "самоназвание в кавычках");
}

#[test]
fn a_second_request_is_a_line_not_a_second_screen() {
    let a = Ask::new("Запрашивается разрешение").queued(1);
    assert_eq!(a.queue_line().as_deref(), Some("Пока этот вопрос не решён, пришёл ещё один запрос. Он будет задан следом."));
    assert!(Ask::new("Запрашивается разрешение").queue_line().is_none(), "очереди нет — строки нет");
}

#[test]
fn an_unnamed_side_gets_no_invented_line() {
    let lines = Side { who: None, print: "b108 2ac7".into(), said_name: None, thing: "Агентский клиент".into() }.lines();
    assert_eq!(lines, vec!["b108 2ac7".to_string(), "Агентский клиент".to_string()]);
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 ask`
Expected: FAIL, модуля нет.

- [ ] **Step 3: Реализовать `Side::lines`, `Ask::queue_line` и отрисовку в `src/ask.rs`**

Вид: занимает всё, что ему дали; две колонки предметов со стрелкой между ними, стрелка смотрит на сторону с базой (`Toward`); строка прав; срок тихой строкой; в подвале тихая кнопка отказа и основная — согласия. Меню нет, красного нет.

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/ask.rs src/lib.rs
git commit -m "Важный вопрос: экран на всё окно, отпечаток выше самоназвания"
```

---

### Task 8: Обычный диалог — поверх

**Files:**
- Create: `src/dialog.rs`
- Modify: `src/lib.rs` (`pub mod dialog;`, `pub use dialog::Dialog;`)
- Test: `src/dialog.rs`

**Interfaces:**
- Produces: `Dialog::new(title: impl Into<SharedString>)`, `.says(..)`, `.rows(Rows)`, `.action(Button)`, `.on_close(..)`; `fn has_foot(&self) -> bool`; `fn cancel_label(&self) -> &str` — подпись отмены (её зовёт проба шага 1, а в перечне её не было: дефект листа, назван исполнителем 23.12).

- [ ] **Step 1: Написать падающие пробы**

```rust
#[test]
fn a_dialog_without_an_action_is_a_message() {
    assert!(!Dialog::new("Код скопирован").has_foot());
}

#[test]
fn an_action_brings_the_quiet_way_out_with_it() {
    let d = Dialog::new("Отозвать разрешение?").action(Button::new("revoke", "Отозвать"));
    assert!(d.has_foot());
    assert_eq!(d.cancel_label(), "Отмена", "отмена — законный исход, и у неё своё слово");
}
```

- [ ] **Step 2: Прогнать и убедиться, что падают**

Run: `cargo test -j 2 dialog`
Expected: FAIL, модуля нет.

- [ ] **Step 3: Реализовать `Dialog` в `src/dialog.rs`**

Коробка посреди окна, за ней окно приглушено, но видно. Заголовок, ✕ справа, строка-другая о последствии, при нужде `Rows`. Подвал: тихая «Отмена» и основная кнопка.

- [ ] **Step 4: Прогнать пробы**

Run: `cargo test -j 2`
Expected: PASS.

- [ ] **Step 5: Коммит**

```bash
git add src/dialog.rs src/lib.rs
git commit -m "Обычный диалог: поверх приглушённого окна, называет последствие"
```

---

### Task 9: Витрина и выпуск `v0.3.0`

**Files:**
- Modify: `examples/gallery.rs`
- Modify: `Cargo.toml` (версия)
- Modify: `README.md`

**Interfaces:**
- Consumes: всё, что добавили задачи 1–8.

- [ ] **Step 1: Показать в витрине новые органы**

Чип со свичем; `Rows` с прозаическим значением; панель с правимым заголовком в трёх состояниях; оба диалога; оболочка в режиме «поверх» с вкладками в шапке.

- [ ] **Step 2: Прогнать сторожей и весь набор**

Run: `cargo test -j 2 --all-targets`
Expected: PASS. Сторож `nothing_of_ours` и сторож цвета числом обходят и витрину — новые органы обязаны им подчиняться.

- [ ] **Step 3: Поднять версию до `0.3.0` и назвать ломающее в README**

**Поправка 23.12 — дефект листа, двенадцатый, назван исполнителем задачи 9.**
Здесь стояло, что ломают подпись `theme::install` (задача 1) и смысл
`Row::value` (задача 5). Это неверно: сверка `git diff v0.2.1 HEAD -- src/`
показывает, что из публичных имён не убрано ни одного — единственная строка
со знаком минус это вывоз `Panel`, расширенный до `{KeyAnswer, Panel}`.
Задача 1 добавила `install_with` рядом с `install`, задача 5 — `prose` рядом
с `value`; подписи обеих не менялись. Органы `Ask` и `Dialog` новые, ломать
им нечего: `id` первым доводом берут имена, которых в 0.2.1 не было вовсе.
Значит выпуск **добавляющий**, и README называет его так. Сказать прямо:
`volt-window` остаётся на своём теге и переезжает, когда ему самому что-то
отсюда понадобится.

- [ ] **Step 4: Коммит и тег**

```bash
git add -A
git commit -m "Выпуск v0.3.0: восемь доработок под переосмысленное окно"
git tag v0.3.0
```

---

### Task 10: `Shell` принимает режим и читает раскладку

**Исполняется сразу после задачи 4**, а не последней: код раскладки тогда ещё свеж. Номер поздний только потому, что задача добавлена по ходу — её не было в первой редакции плана.

**Зачем она появилась.** Задачи 3 и 4 дали арифметику, до которой сам орган не дотягивается: `Shell::render` зовёт `layout(...)`, а та жёстко ставит `PanelMode::Fitted`. Значит в режим «поверх» оболочку поставить нечем, а `head` и `panel_top` никто не читает. Найдено исполнителем задачи 4.

**И второе, того же рода, найденное ревью задачи 4:** `render` не читает и `Layout::work` — он пересчитывает ширину середины своей рукой (`free = viewport - rail_w - r.reserve`) и **без** `.max(FLOOR)`, которым расчёт защищает `work`. Одна величина, две формулы, вторая слабее. Пока они совпадают случайно.

**Files:**
- Modify: `src/shell.rs` (`Shell`, `Shell::render` около строки 447)
- Test: `tests/the_shell_reads_the_layout.rs` (создать)

**Interfaces:**
- Consumes: `PanelMode`, `layout_with`, поля `Layout::{work, head, panel_top}` из задач 3 и 4.
- Produces: `Shell::panel_mode(self, mode: PanelMode) -> Self`; умолчание — `PanelMode::Fitted`, прежнее поведение.

- [ ] **Step 1: Написать сторожа, читающего исходник**

Орган отрисовки пробой не покрыть, но вторую формулу — можно: она видна в тексте. Приём тот же, что у `tests/colours_come_from_the_theme.rs`.

```rust
#[test]
fn the_shell_does_not_recompute_what_the_layout_already_gave() {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell.rs"),
    ).unwrap();
    let render = src.split("fn render(").nth(1).expect("у Shell есть render");
    for forbidden in ["viewport - rail_w", "viewport - r.rail", "- r.reserve"] {
        assert!(!render.contains(forbidden),
            "середину считает раскладка, а не отрисовка: в render нашлось «{forbidden}»");
    }
}
```

- [ ] **Step 2: Прогнать и убедиться, что падает**

Ожидается отказ с названным куском: сегодня `render` считает `free` сам.

- [ ] **Step 3: Завести `Shell::panel_mode` и перевести `render` на `layout_with`**

`render` зовёт `layout_with(viewport, rail, panel, self.panel_mode)` и дальше берёт у неё **готовое**: ширину середины из `r.work`, верх висячей панели из `r.panel_top`. Своей арифметики не оставляет.

- [ ] **Step 4: Прогнать — сторож зелёный, прежние 38 на месте**

- [ ] **Step 5: Замерить сторожа подменой**

Верни в `render` одну отнятую формулу, покажи, что сторож краснеет и называет её, верни обратно. Без этого замера сторож стережёт только то, что строки нет.

- [ ] **Step 6: Коммит**

```bash
git add src/shell.rs tests/the_shell_reads_the_layout.rs
git commit -m "Оболочка читает раскладку, а не считает её заново"
```

## Чего в этом плане нет

**Пункт 8 замысла** («поле ввода — приём ящика») работы в ящике не даёт: решением владельца подчёркивание отменено, фокус показывает рамка `ring`, которую органы уже красят. Всё, что ему нужно, — чтобы тема умела задавать `ring` по половинам, а это задача 1.

**Находки F1, F4, F5** критики живут в теме приложения, не в ящике: их место — в работах по 1c-connect.
