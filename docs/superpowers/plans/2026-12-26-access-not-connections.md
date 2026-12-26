# Доступ вместо соединений: план сноса

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** заменить «соединение с ролями» двумя записями — база и ребро — так, чтобы на вопрос «кто до какой базы дотягивается и что ему можно» отвечала одна функция.

**Architecture:** новая книга рёбер (`access.rs`) заводится РЯДОМ со старыми носителями и сперва становится единственным ответчиком на вопрос «можно ли» (`access::can`); старые книги при этом ещё живы, но их больше не спрашивают. Дальше у них по одному отбирают предмет: код (становится вариантом держателя), набор умений (переезжает на ребро), «текущее» (становится ссылкой «в работе»), и последним распадается сам `[[connection]]`. Экран собирается заново ОТДЕЛЬНЫМ планом, после: пока модель не улеглась, окно рисовало бы то, что завтра поменяется.

**Tech Stack:** Rust 1.99.1, `serde`/`toml` (настройки), `iroh` 1.4 (транспорт), `gpui` + `okta-ui` 0.30.1 (окно).

**Spec:** `docs/superpowers/specs/2026-12-26-access-not-connections-design.md` — читать целиком перед первой задачей; разделы 3 (мантра), 6 (функция «можно ли»), 7 (два рычага), 11 (порядок сноса) и 12 (решения владельца) связывают каждую задачу.

## Global Constraints

- **Слова экрана и сообщений — только из словаря** (замысел, раздел 9): информационная база, компьютер, этот компьютер, доступ, профиль, права доступа, код доступа, подключена, в сети / не в сети, действует / приостановлен. Запрещены как слова умершей модели: соединение, текущая, сделать текущим, режим, роль, принимаю/подключаюсь, local/tunnel, дом, здесь/там, гость, партнёр, хост, потолок, toolset, read_only.
- **Машине не приписывается речь.** Не «принимаю подключения», а «Доступ к базе выдан компьютеру „…“».
- **Миграций не пишем** (замысел, «Файлы у людей»): в проде никого, живой файл один — владельца. Старые ключи ОТВЕРГАЮТСЯ с называнием новых; книга начинает пустой.
- **Одна мера на один вопрос.** Починка, заводящая признак-приближение рядом с настоящей мерой, считается несделанной.
- **`может` — одна функция с тремя ветвями** (замысел, раздел 6). Ни таблиц N×M, ни второй проверки у дочернего моста: ребёнок доверенный, вся защита в двери.
- **Два рычага на двух концах** (раздел 7): «приостановить» — только у ребра `Сторона`, «в работе» — у держателя. На одной строке оба не стоят никогда.
- Пробы и clippy — на сборочной: `./scripts/gpu-retry.sh cargo test -p onec-connect --features gui`, зов ИЗ своего дерева. Здесь только `cargo check`.
- Отладочный бинарь к другой машине не едет: для просмотра собирать `--release`.

## Review Focus

Пять случаев, которые замысел подразумевает, но ни одна задача не проверяет сама:

1. **Ребро есть, базы нет** (номер в ребре указывает в пустоту — база удалена, пока окно было закрыто). Ожидание: `может` отвечает `НетДоступа`, строка на экране не рисуется, а не паника по индексу. Пробу — в задаче 1.
2. **Два ребра на один ключ** (`(база, держатель)` повторился в файле руками). Ожидание: чтение отвергает файл с называнием повтора, а не берёт последнее молча. Пробу — в задаче 1.
3. **Код введён дважды** (человек вставил один код на двух компьютерах). Ожидание: второй получает «код уже использован», ребро одно. Пробу — в задаче 3.
4. **Приостановленное ребро у стороны, которая прямо сейчас в сети.** Ожидание: дверь отвечает «доступ приостановлен», связь при этом не рвётся. Пробу — в задаче 4.
5. **«В работе» указывает на отозванное ребро** (владелец отозвал, пока держатель работал). Ожидание: ссылка гаснет сама при чтении книги, «Активная база не выбрана», без паники и без мёртвой строки. Пробу — в задаче 5.

---

## Задача 1: Книга рёбер заводится рядом

**Files:**
- Create: `setup/1c-connect/src/access.rs`
- Modify: `setup/1c-connect/src/lib.rs` (объявить модуль)
- Test: там же, `#[cfg(test)] mod tests`

**Interfaces:**
- Produces: `Base { id: BaseId, name, path, db_user, db_password, publication, platform, configuration, project }`; `Edge::{Mine { base: BaseId, holder: Holder }, Theirs { owner: EndpointId, says_owner: String, their_base: BaseId, says_base: String, allowed: Abilities, used: Abilities, project: String }}` — `says_owner` это самоназвание чужого компьютера (замысел, раздел 3: «владелец: отпечаток, „имя стороны“»): непроверенное, на экране в кавычках, проверенное рядом — отпечаток. Без него имена чужих машин остались бы у `enrolled::Book` вторым носителем, то есть снос не состоялся бы (поправлено 26.12.2026 по находке ревью задачи 1) — у чужого ребра ДВА набора: `allowed` это памятка о выданном (правду о нём знает дверь владельца), `used` — самоограничение держателя (замысел, п. 12.3), и расширить себе разрешённое оно не может; `Holder::{Me { allowed: Abilities }, Party { key: EndpointId, says_name: String, right: Right }, Awaited { code_hash: [u8; 32], good_until: SystemTime, allowed: Abilities }}` — **набор живёт у ДЕРЖАТЕЛЯ, а не у ребра** (замысел, раздел 3: «разрешено… у Я и Ожидается»), и у стороны он внутри `Right`: иначе у приостановленного ребра оказалось бы два носителя одного набора, то есть ровно тот разряд дефектов, который этот снос и лечит (поправлено 26.12.2026 по находке исполнителя задачи 1); `Right::{Acts(Abilities), Paused(Abilities)}`; `Ability` (перечисление умений, исчерпывающее) и `Abilities` (их набор); `Identity::{Me, Key(EndpointId)}` — чьё тождество спрашивают; `Verdict::{Yes, NoAccess, Paused, NotAllowed(Ability)}`; `AccessBook::{open(&Path), bases(), edges(), can(&self, who: &Identity, base: BaseId, what: Ability) -> Verdict, working() -> Working}`; `Working::{None, Mine(BaseId), Theirs(EndpointId, BaseId)}`.
- Consumes: ничего. На этой задаче книгу никто не зовёт.

- [ ] **Шаг 1: Пробы на форму записей**

```rust
#[test] fn an_edge_with_no_base_is_no_access()        // Review Focus 1
#[test] fn two_edges_on_one_key_are_refused_by_name() // Review Focus 2
#[test] fn a_code_is_an_unborn_edge_not_a_record()    // Holder::Awaited, отдельного хранилища нет
#[test] fn paused_keeps_the_abilities_it_was_given()  // Right::Paused(Abilities), набор не теряется
```

- [ ] **Шаг 2: Прогнать — падают на отсутствии модуля**

Гнать: `./scripts/gpu-retry.sh cargo test -p onec-connect access::`
Ожидание: FAIL, «unresolved module».

- [ ] **Шаг 3: Записи и чтение `access.toml`**

Формат — `[[base]]` и `[[edge]]`, ссылка «в работе» столбцом в том же файле (замысел, «Приходит»). Повтор ключа `(база, держатель)` — ошибка чтения с называнием обоих мест; номер базы, которого нет, при чтении НЕ отвергается (база могла уйти законно) — его ловит `can`.

- [ ] **Шаг 4: `can` — три ветви**

```rust
pub fn can(&self, who: &Identity, base: BaseId, what: Ability) -> Verdict
```
Матч исчерпывающий, `_` запрещено. Поиска по списку нет: ключ `(база, держатель)`.

- [ ] **Шаг 5: Прогон и clippy**

- [ ] **Шаг 6: Коммит** — «Книга рёбер заведена рядом: две записи и одна функция „можно ли“»

---

## Задача 2: «Можно ли» спрашивают только у книги

**Files:**
- Modify: `setup/1c-connect/src/door.rs` (проверка на каждый вызов), `setup/1c-connect/src/bridge.rs:1216-1220` (снять `read_only` у ребёнка), `setup/1c-connect/src/access.rs` (переходник от живых настроек)
- Test: `setup/1c-connect/src/door.rs` tests, `setup/1c-connect/src/access.rs` tests

**Interfaces:**
- Consumes: `access::AccessBook::can` (задача 1).
- Produces: `access::from_live(&Cfg, &enrolled::Book) -> AccessBook` — переходник, которым книга наполняется из того, что уже лежит у человека. Он временный и уйдёт в задаче 6; его докстрока обязана это сказать и назвать задачу.

- [ ] **Шаг 1: Проба — дверь спрашивает книгу, а не настройки**

```rust
#[test] fn the_door_asks_the_book_and_nothing_else()   // сторож по тексту `fn_body`: ни `cfg.role`, ни `mode`, ни `Contract`
#[test] fn the_child_bridge_is_trusted_in_full_force() // `read_only` у ребёнка не ставится никогда
```

- [ ] **Шаг 2: Прогнать — падают**

- [ ] **Шаг 3: Переходник `from_live`**

- [ ] **Шаг 4: Дверь зовёт `can` на каждый вызов**, для своих агентов тоже (держатель `Me`).

- [ ] **Шаг 5: Снять вторую меру у моста** — `wire::folded_write` и `read_only` перестают решать; удалять их здесь нельзя (зовущие ещё есть) — пометить `#[deprecated]` с называнием задачи 4.

- [ ] **Шаг 6: Прогон, clippy, коммит** — «Ответчик на „можно ли“ стал один: старые книги живы, но их не спрашивают»

---

## Задача 2б: Дверь спрашивается на каждой дороге, отзыв рвёт дозвоненный разговор

Выделена из задачи 2 на пределе кругов (26.12.2026): три находки, пришедшие шестыми, относятся к дорогам, которых задача 2 не касалась, и ревью одного шага перестало бы быть проверкой одной мысли.

**Files:**
- Modify: `setup/1c-connect/src/bridge.rs` (`Route::OurCall`), `setup/1c-connect/src/peer.rs` (`Cmd::Revoke`, `Live`), `setup/1c-connect/src/access.rs`
- Test: там же

**Interfaces:**
- Consumes: `access::can`, `door::may`, `peer::Admitted` (задача 2).
- Produces: ничего нового наружу; дорога `OurCall` начинает спрашивать дверь про `Ability::ProjectFiles`.

- [ ] **Шаг 1: Пробы**

```rust
#[test] fn the_project_tools_ask_the_door_too()            // отозванной стороне git-инструменты не отвечают
#[test] fn a_paused_party_loses_every_route()              // «приостановлен» закрывает ВСЕ дороги, не только базу
#[test] fn a_revoke_cuts_a_dialled_talk_as_well()          // отзыв обрывает и дозвоненный разговор
```

- [ ] **Шаг 2: Прогнать — падают**

- [ ] **Шаг 3: `Route::OurCall` спрашивает дверь.** `NoAccess` и `Paused` — отказ на ЛЮБОЙ дороге; `NotAllowed(WriteData)` закрывает только то, что меняет базу. Граница та же, что названа в `bridge.rs`: потолок записи не про «что может писать», а про «что меняет базу», — но отказ в доступе и приостановка не про границу, а про то, допущен ли спрашивающий вообще.

- [ ] **Шаг 4: Отзыв обрывает дозвоненный разговор.** Сегодня в паре B рвать нечем (`reins: None`), и «записи нет» перестаёт отличаться от «записи не было»: запасной путь выписывает ребро отозванному. Отзыв обязан снимать разговор у `Live`, чтобы доказательство допуска умерло вместе с ним.

- [ ] **Шаг 5: Прогон на сборочной, clippy, коммит**

---

## Задача 3: Код — вариант держателя, а не вещь

**Files:**
- Delete: `setup/1c-connect/src/codes.rs`
- Modify: `setup/1c-connect/src/agentkey.rs` (снять `Pending`), `setup/1c-connect/src/contract.rs` (восемь состояний → нет записи вовсе), `setup/1c-connect/src/enroll.rs`, `setup/1c-connect/src/access.rs`
- Test: `setup/1c-connect/src/access.rs`

**Interfaces:**
- Produces: `AccessBook::issue_code(base: BaseId, good_for: Duration) -> Code` (пишет ребро `Holder::Awaited`), `AccessBook::redeem(code: &Code, who: EndpointId, says_name: String) -> Result<(), Refusal>` (вписывает держателя; ребра `Awaited` после этого не существует), `Refusal::{Expired, AlreadyUsed, Unknown}`.

- [ ] **Шаг 1: Пробы**

```rust
#[test] fn a_second_redemption_of_one_code_is_refused() // Review Focus 3
#[test] fn an_expired_code_disappears_when_the_book_is_read()
#[test] fn issuing_a_code_twice_replaces_the_awaited_edge() // прежний код гаснет, второго ожидания не бывает
```

- [ ] **Шаг 2: Прогнать — падают**
- [ ] **Шаг 3: `issue_code`/`redeem` на книге**
- [ ] **Шаг 4: Снять `codes.rs`, `agentkey::Pending` и состояния `Contract`**; зовущих перевести на книгу.
- [ ] **Шаг 5: Прогон, clippy, коммит** — «Код доступа стал недородившимся ребром; хранилищ кодов больше нет»

---

## Задача 4: Права доступа переезжают на ребро

**Files:**
- Modify: `setup/1c-connect/src/cfg.rs` (снять `profile`, `write`, `tools`, `toolset` у `Connection`), `setup/1c-connect/src/wire.rs:594` (снять `folded_write`), `setup/1c-connect/src/bridge.rs`, `setup/1c-connect/src/skills.rs`, `setup/1c-connect/src/access.rs`
- Test: `setup/1c-connect/src/access.rs`

**Interfaces:**
- Produces: `access::profile_of(allowed: &Abilities) -> Profile` — имя набора ВЫЧИСЛЯЕТСЯ из прав, а не хранится: `Profile::{Developer, BusinessUser, Custom}`. Хранится только набор.
- Consumes: `Right::{Acts, Paused}` (задача 1).

- [ ] **Шаг 1: Пробы**

```rust
#[test] fn the_profile_name_is_computed_not_stored()      // снял право — имя само стало «настраиваемый»
#[test] fn a_paused_party_in_the_network_is_told_so()     // Review Focus 4
#[test] fn two_parties_of_one_base_hold_different_rights() // ради чего множественный доступ и затевался
#[test] fn the_holder_can_narrow_but_never_widen()         // `used` ⊆ `allowed`; расширение отбрасывается, а не отвергается криком
#[test] fn a_refusal_from_the_door_updates_the_note()      // памятка правится отказом, второй правды о выданном нет
```

- [ ] **Шаг 2: Прогнать — падают**
- [ ] **Шаг 3: `profile_of` и правка набора на ребре**
- [ ] **Шаг 4: Снять `profile`/`write`/`tools`/`toolset`/`folded_write`** и всех их зовущих.

- [ ] **Шаг 5: Донести до двери СЫРОЕ объявление стороны** (долг задачи 2, перенесён сюда 26.12.2026). Сегодня `enroll::Outcome` складывает объявление из `hello` со своим разрешением на месте (`enroll.rs:1584`, `1827`) и отдаёт наружу только итог; до двери доезжает он, то есть `cfg.may_write` входит в приговор дважды. Направление безопасное — сложенное не шире ни одной половины, — но мера полуторная, и чинится она здесь, где `write` умирает по существу. Форму `Outcome` разбирают в 41 месте девяти файлов; половинчатый путь (сырое у пары A, сложенное у пары B) запрещён — это две меры вместо полуторной.

```rust
#[test] fn the_party_declaration_reaches_the_door_unfolded() // наше разрешение в приговор дважды не входит
```
- [ ] **Шаг 5: Прогон, clippy, коммит** — «Права доступа живут на ребре, имя профиля вычисляется»

---

## Задача 5: «Подключена» вместо «текущей»

**Files:**
- Modify: `setup/1c-connect/src/cfg.rs` (снять `Cfg::current`), `setup/1c-connect/src/gui/exclusive.rs` (снять целиком), `setup/1c-connect/src/gui/panel.rs` («Сделать текущим» и всё о нём), `setup/1c-connect/src/access.rs`
- Test: `setup/1c-connect/src/access.rs`, `setup/1c-connect/src/gui/panel.rs`

**Interfaces:**
- Produces: `AccessBook::set_working(Working) -> Result<(), String>`, `AccessBook::working() -> Working`. Ставится ОДНОЙ ссылкой: прежнее гаснет тем же движением, и «выключить соседей» как отдельного действия не существует.

- [ ] **Шаг 1: Пробы**

```rust
#[test] fn working_points_at_one_edge_or_none()
#[test] fn a_revoked_edge_drops_the_working_link_on_read() // Review Focus 5
#[test] fn switching_working_touches_no_party_edge()       // чужие доступы не трогаются
```

- [ ] **Шаг 2: Прогнать — падают**
- [ ] **Шаг 3: `set_working`/`working` и гашение ссылки при чтении**
- [ ] **Шаг 4: Снять `current`, `exclusive`, «Сделать текущим»** со всеми их пробами и вопросами-диалогами.
- [ ] **Шаг 5: Прогон, clippy, коммит** — «Понятие „текущего“ снято: его место заняла одна ссылка „подключена“»

---

## Задача 6: `[[connection]]` распадается на базу и рёбра

**Files:**
- Modify: `setup/1c-connect/src/cfg.rs` (снять `Connection`: `mode`, `role`, `base_here`, `gone_*`), `setup/1c-connect/src/gui/kinds.rs` (снять целиком), `setup/1c-connect/src/enrolled.rs` (снять `Book`, `Party`, `Partners`), `setup/1c-connect/src/guests.rs`, `setup/1c-connect/src/access.rs` (снять переходник `from_live`)
- Test: `setup/1c-connect/src/cfg.rs`, `setup/1c-connect/src/access.rs`

**Interfaces:**
- Consumes: всё, что задачи 1–5 уже перенесли.
- Produces: чтение настроек возвращает `Vec<Base>`; рёбра читаются только из `access.toml`.

- [ ] **Шаг 1: Пробы**

```rust
#[test] fn an_old_key_is_refused_by_naming_the_new_one() // `mode`, `role`, `base_here`, `[[connection]]`
#[test] fn no_field_becomes_meaningless_at_some_value()  // проверка замысла (раздел 7): признаков-родов не осталось
```

- [ ] **Шаг 2: Прогнать — падают**
- [ ] **Шаг 3: `[[base]]` вместо `[[connection]]`, отказ по старым ключам словами**
- [ ] **Шаг 4: Снять `mode`, `role`, `base_here`, `Combo`, `kinds`, `enrolled`, `guests.toml`, переходник `from_live`**
- [ ] **Шаг 5: Полный прогон на сборочной, clippy, коммит** — «Соединение распалось: база отдельно, доступ отдельно»

---

## Что НЕ входит

- **Экран «Доступ»** — отдельный план по разделам 8 и 13 замысла. Органу `Srv::value` (правое значение у узла) до него надо появиться в ящике.
- **Предел числа мостов словом в настройках** (замысел, «Ресурсная плата») — отдельной задачей после сноса: сейчас его назвать не из чего.
- **«Приостановить все доступы стороны»** одним жестом — он живёт на заголовке стороны, то есть на экране; модель для него готова уже задачей 4.
