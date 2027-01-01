# Рама: дороги и меры доступа 1c-connect

Снято чтением кода и графа зовущих 29.12.2026, дерево `E:\dev1C\.worktrees\access-not-connections`, ветка `access-not-connections-6.4-role`, HEAD `54b89a6`. **Дерево в этот момент грязное**: `channel.rs`, `codes.rs`, `door.rs`, `enroll.rs`, `peer.rs` правятся исполнителем десятой задачи (−438/+158 строк по `git diff --stat`), за время чтения строки в `peer.rs` сдвинулись на восемь. Поэтому ниже **только имена функций, номеров строк нет нигде**. Что видно в правке: снос `codes::Given`, `Outcome::EnrolledHere`, встречной грамоты `EnrollOk::ticket_secret` и обобщения `G` у `accept_side*` — оно учтено как «уже уходит».

**Имена с 1.01.2027** (решение владельца, свод принципов): `door.rs` разделён на `control.rs` — управляющий канал — и `authorize.rs` — проверка доступа (`may`, `granted_for`, `may_project_files`); `guest::Door` стал `guest::Entry` — гостевой вход. Ниже имена оставлены так, как были сняты 29.12: это замер, а не словарь, и переписывать его без повторного замера нельзя. Читайте `door::may`, `door::granted_for`, `door::may_project_files` как `authorize::…`, остальное `door::` — как `control::`.

Чем мерил: `grep -rn` по `src/**/*.rs` с отсечением тестов по первому `#[cfg(test)]` файла (у `enroll.rs`, `cfg.rs`, `ops_host.rs`, `gui/save.rs` первый `#[cfg(test)]` стоит рано — для них счёт поправлен чтением). Число в строке — число продуктовых мест, которое повторит чужая рука той же командой.

---

## 1. Словарь мер: какой вопрос — кто отвечает

| Вопрос | Единственный ответчик (должен быть) | Где зовут (продуктовых мест, сито) | Замечание |
|---|---|---|---|
| **Кто это** — тождество узла | `iroh` даёт `remote_id`; у нас оно становится `Admitted` только в `peer::Live::admits` (`Admits.proof`) | `live.admits(` — 4: `peer::sync_folder`, `serve_folder`, `serve_blob`, `Admission::from_cards` | Тип закрывает потерю тождества: `Admitted` наружу выходит только приклеенным к потоку (`Admission::incoming` → `Incoming::FromPeer`). |
| Кто это — гость двери | `guests::Guests::allowed`/`is_allowed` (ключ в списке гостей) | `guests.(is_)allowed(` — 5, все в `guest.rs`: `Door::admit`, `one_call`, `gated` (×1 в ветви предела), `until_allowed`, `until_revoked` | Две подписи нарочно: `allowed` сворачивает «не знаю» в «нет» (допуск), `is_allowed` различает (сторож отзыва, предел первой строки). |
| Кто это — клиент по адресу | `agentkey::Keys::knocking` (общий ключ карточки) → `Asker::ByAddress` («тождества нет») | `http::verdict` — 1 | Решение владельца 26.12: ключ называет пул клиентов карточки, не компьютер. |
| Кто это — местный агент | `Incoming::Local` → `Asker::Mine` | `session::Incoming::split` — 1 место перевода случая в тождество | Единственный матч, собирать тождество по признакам негде. |
| **Можно ли вообще** — холодный замок | `gate::cold_gate` через `gate::gate_now` | `gate_now(` — 6: `gui::link::refresh_gate`, `gui::launched`, `main::connect`, `main::serve` (сборка без окна), `ops_host::run_mcp`, `gui::save::save_locks_gate` (предсказание, не замок) | Дорог к обслуживанию пять (замер 6.3), замок один. Предмет запрета — поимённо `Cfg::stale_prohibition` (1 читатель: `cold_gate`). |
| Можно ли вообще — строгое чтение | `Cfg::load` → `load_with` → `refuse_on_read_notes` + `blocking_undecryptable` + `validate` | `Cfg::load(` — 2: `main::run` (не-терпимые команды), `ops_host::mcp_tick`/`run_mcp` | Терпимое `load_unchecked*` — 9 мест: окно (`launched`, `window`), дверь (`door::settings`), узел (`peer::Machine::read_with`, `sync_folder`, `serve_folder`, `serve_blob`, `card_names`), `main::run` для 13 «смотрящих» команд. |
| Можно ли вообще — отказ разбора | `TryFrom<CfgFile>` в `cfg.rs`: `moved_*`, `role` со словом «не принимаю» (`role_refused_incoming`) — `Err` для ОБОИХ читателей | внутри разбора, 1 | Это закрытие ТИПОМ: терпимое чтение его не снимает. |
| Можно ли вообще — один экземпляр | `single_instance::acquire` | 3: `gui::launched`, `main::connect`, `main::serve` | Замок = управляющая дверь. |
| Можно ли вообще — включено ли обслуживание | `session::Serving::now` (живой `Open`) | `serving.now()` — `Admission::from_cards`, `guest::Door::open_now`, `guest::until_base_leaves` | Для подкоманды `mcp` — файл-признак `allow::decide(file, connector_alive)` (пишут 6 мест: `set_serving`, `quit`, `launched`, `OffOnExit`, `connect`, `serve`). |
| Можно ли вообще — та ли карточка | `session::Serve::is_for` | `is_for(` — 4: `Open::is_for` ← `Admission::from_cards`; `http::verdict`, `http::Children::sweep`, `http::answer` | Одна мера, два читателя — по замыслу. |
| **Допущен ли поток вызовов** | `peer::Admission::from_cards` — четыре вопроса (база здесь → поток жив → обслуживание включено → карточка текущая) | `Admission::of(` — 1: `serve_calls` | Доказательство рождается ПОСЛЕ четырёх вопросов. |
| **Что ему можно** — право на вызов | `access::AccessBook::can` через `door::may` | `.can(` — 2: `door::may`, `door::granted_for`. `door::may(` — 2 (`bridge`, оба про `AlterBase`); `may_project_files(` — 3 (`bridge` ×2, `peer::may_have_project_files`); `granted_for(` — 1 (`bridge::mcp_command_guarded`) | Пересечение наборов — одно выражение `access::in_set`. |
| Что ему можно — вид рождения ребёнка mcp-1c | `door::granted_for` (`--toolset`/`--access`) | 1 | Названная конечная точка: вызовы mcp-1c никто не разбирает; ключи ребёнка — единственная мера на этой трубе. |
| Что ему можно — папка проекта | `door::may_project_files` → `may(…, ProjectFiles)`; для `Asker::Mine` — `Yes` без книги | 3 (см. выше) | `peer::may_have_project_files` — одно выражение на опись и на отдельный файл. |
| Что выдано стороне (набор на коде) | `access::to_a_party(project)` | `to_a_party(` — 4: `codes::issue` (кладёт на код), `peer::Machine::of` (объявляет `Card::write`), `peer::access_label`, `gui::ask` (слова) | Один ответчик на код и на слово провода; **ребро после гашения несёт КОПИЮ**, см. находку Д-6. |
| Что выдано своим агентам | `access::granted_here` (ребро `Holder::Me`) | `granted_here(` — 6: `gui::adopt_cfg`, `gui::launched`, `peer::sync_folder`, `serve_folder`, `Machine::of`, `session::Live::rights_now` | Пишет ровно `access::grant_to_my_agents` ← `gui::save::set_profile` (1 продуктовый зовущий). |
| **Не отозван ли** — сторона | ребро есть/нет (`AccessBook::can` → `NoAccess`) + запись допуска `enrolled::Book::enrolled_to` (только для возврата и щели) | `enrolled_to(` — 3: `enroll::accepting` ×2 (перечень баз возврата; отложенная карточка), `peer::answering` (перепроверка щели) | Снимает `access::revoke_party_everywhere` — **2 зовущих** (`door::revoke_party_for`, `gui::panel::revoke_party`), порядок внутри один. Живой поток режет `Peer::revoked` → `Cmd::Revoke` → `Live::cut` (до и после записей). |
| Не отозван ли — гость | `Guests::revoke` ← `Peer::revoke_agent` (`Cmd::RevokeAgent`) ← `enroll::revoke_allowed` | `revoke_allowed(` — 2: `door::revoke_agent_for`, окно | Живого рубит `guest::until_revoked` тактом `WATCH`. |
| Не отозван ли — клиент по адресу | `agentkey::Keys::revoke` ← `enroll::revoke_allowed`; живого выметает `http::Children::sweep` (на запрос и тактом `SWEEP_EVERY`) | 2 | Цена названа: до минуты живого моста после отзыва. |
| **Не приостановлен ли** | `Right::Paused` → `Verdict::Paused` в `can` | Ставит `access::deny_party` (первый шаг отзыва) и `access::pause_party`. **`pause_party(`/`resume_party(` — 0 продуктовых зовущих** (только пробы) | Рычага «приостановить» у человека нет; `Paused` достижим только как половина незавершённого отзыва. Проба `access.rs` «ДОСТИЖИМО продуктом» — правда наполовину. |

---

## 2. Дороги внутрь программы

Обозначения: `→` шаг; `⑂` развилка; `[M]` мера; `[—]` меры нет и это названо.

### Д-1. Входящий разговор по каналу (чужое действие: партнёр звонит)

`channel::accept_all` → `peer::answering(kit, tx, live, serves, channels, control, peer)`.

1. `[M] Book::open` — книга допуска не открылась → разговор кончен (`Fail`).
2. `Machine::read(&kit)` — **снимок карточек и самоограничения один на весь разговор** (терпимое чтение, `Unreadable` → отказ той стороне словами `SETTINGS_UNREADABLE`).
3. `enroll::first_frame` ⑂ по первому кадру:
   - `McpOpen` → **Д-2**;
   - `FolderListing` → `serve_folder` (**Д-3**); `FolderWant` → `serve_blob` (**Д-3**);
   - иное → `accept_side_with` → `accepting`:
     - `[M]` кадр не `Hello` → `UNKNOWN_MESSAGE`;
     - `[M]` версия протокола;
     - `[M] Cards::pile` — настройки не прочитались → `LOCK`/`SETTINGS_UNREADABLE`;
     - `[M] cfg::Mismatch::of_sides(WithBase, side)` — **стоит ДО развилки «заявка/возврат»** (починка 6.4, форма 3 закрыта): назвавшийся `WithBase` отказан на обеих половинах;
     - перечень баз: по каждой карточке кучи `[M] book.enrolled_to(card, peer)` с фильтром `p.side == side` и обновлением `peer_write`;
     - ⑂ `Why::Return(named)` **возврат**: `[M]` карточка названа и есть в перечне → `HelloOk` + `Outcome::Already`; не названа и перечень из одной → она; из нескольких → `UNNAMED_RETURN`; не нашлась → `[M] cards.aside` + `book.enrolled_to` (слова «отложена» только зачисленному) → иначе `NOT_ENROLLED_TEXT`. **На этой половине книга рёбер не спрашивается вовсе** — право у возврата нулевое, оно спросится у двери на каждом вызове (Д-2).
     - ⑂ `Why::Enroll` **заявка**: `HelloOk(narrowest)` → `Enroll{ticket_secret, says_name}` → `[M] decode_secret` → `[M] AccessBook::granted` (не прочлась → `LOCK`) → `[M] access::awaiting` (не портит) → `[M] Cards::by_base` (обе кучи) → `[M]` карточка в принимающей куче, иначе `aside`/`NO_CARD_TEXT` → `[M] claim(secret)` (один разговор на код) → `EnrollWait` → **человек** (`decide`, срок `DECISION`, обрыв звонящего = `burn_code`) → ⑂ `Allow`: `[M] access::redeem` (под замком: код жив, база кода = база НАЗВАННОЙ карточки, иначе `OtherCard`; рождает `EdgeRow::Party{Acts, allowed с кода}`, снимает прежнее ребро той же пары) → `book.enroll` → `EnrollOk`; `Deny`: `burn_code`; `NoAnswer`: код жив.
4. Обе половины сходятся в `answering`: `declared(out)` → `cards.mine_named(agreed)` (**по снимку шага 2**) → `live.remember(peer, card, reins, theirs, we_dialled=false)` → `[M] book.enrolled_to` ещё раз (щель между решением и вожжами, `keep_holding`: `None`/`Some(false)` → рвём) → `channel::hold`.

### Д-2. Поток вызовов по каналу (`McpOpen`)

`serve_calls` → `[M] Admission::of` (четыре вопроса, карточки читаются заново с диска) → `McpOk` → `Serve::serve(Mcp(kind), Incoming::FromPeer(stream, theirs, proof))` → `Incoming::split` → `Asker::Admitted(proof)`:
- mcp-1c (`!inject`): `[M] door::granted_for` при рождении ребёнка (`Err` → ребёнок не поднимается); дальше **голый проброс, меры на вызов нет** — названная конечная точка;
- vrunner (`inject`): на КАЖДУЮ строку `[M] door::may(AlterBase)` (белый список), `[M] door::may_project_files` (список и вызов одним приговором), `off`/лицензия раньше права.
- `door::may`: `[M] proof.alive() && proof.card()==card` → `AccessBook::granted` (не прочлась → `NoAccess` всем) → `from_live` → `reach_of` → `can`.
- Жизнь трубы: `Falls` + `Open::until_stopped`; доказательство умирает с `Talk::life`.

### Д-3. Обмен папкой проекта

Три входа, одна мера права:
- входящая опись `serve_folder`: карточка из кадра той стороны → `cfg` с диска → `[M] live.admits(peer, card)` → `[M] may_have_project_files` → `[M] Busy::take` → `talk`;
- входящая просьба файла `serve_blob`: `[M] live.admits` → `[M] may_have_project_files` → `give_one` (отказ не пишется кадром — только в свой журнал, находка 7.12);
- нажатая кнопка `sync_folder` (окно/`door::sync_for`): `[M] enrolled::route` (куда) → `[M] live.admits(route.key, card)` → `[M] may_have_project_files` → `talk`.
- `may_have_project_files` → `door::may_project_files(Asker::Admitted, agreed = every)` → `may(ProjectFiles)`; приговор ездит ЗНАЧЕНИЕМ в `Side::take`. Четырёх вопросов `Admission` здесь нет нарочно (сеанс 1С папке не нужен).

### Д-4. Исходящий дозвон (решение человека: вставил код / «Подключиться»)

`Peer::dial*` → `Cmd::Dial` → `start_call`: `[M] target` (`Ticket::from_code` — тождество той стороны зашито в код; либо `Partners::of`) → `calling` → `one_round`: `Machine::read` → `mine_named` → сторона по `c.base_here` → `dial_side(call, says_name, ceiling=of_card, side, base)` → исход → `remember` партнёра (ключ у канала, не у кода) → `Watch{ live.remember(peer, card, None, theirs, we_dialled=true), answer_calls }` → `hold`.
- `[—]` «Можно ли этой карточке звонить» — не спрашивается: карточка `Alone` тоже дозвонится и получит `BothHaveBase` от той стороны (фейл-клоузд, слова не о том).
- `answer_calls` (потоки на канале, который открыли МЫ): `McpOpen` → `serve_calls` → `Admission` → `serving_named` требует базу здесь → у звонящей карточки её нет → `NoSuchBase`; `FolderListing`/`FolderWant` → Д-3.
- Права дозвон не выдаёт никогда (сторож `a_return_dial_does_not_bring_back_a_revoked_party`).

### Д-5. Гостевая дверь (чужое действие: агентский клиент стучится узлом)

`guest::accepting` → `talk`: `[M] Door::admit = guests.allowed → open_now (serving.now, base_is_here)`; ⑂ `NotAllowed && open_now().is_ok()` → `[M] seat_for (accepting_now, claim)` → задача `ask_about` → человек → `Taken::apply` → `Door::let_in` (ключ в список, приём закрыт) → иначе `refuse`.
- Потоки: `one_call` → `[M] open_now` снова → ⑂ `guests.allowed(who)` → прямой / `gated` (первая строка проходит, предел `FIRST_LINE` с `is_allowed`, дальше `until_allowed`).
- Сторожа живого: `until_base_leaves`, `until_revoked` (`is_allowed`, «не знаю» ≠ «отобрали»).
- В мост: `Incoming::Guest(stream, key)` → `Asker::Unproven(key)` → `door::may` → **всегда `NoAccess`**; `granted_for` → **названный минимум** `ReadData`, если он есть у агентов владельца И в согласии. Только mcp-1c (`OneC`).

### Д-6. Агентский клиент по адресу (третий порт)

`http::serve_on` → `verdict`: путь/метод → `[M] key_of` → `[M] Keys::knocking` (`Unknown`/`Invited`/`Approved`; занятый замок → 503, не отказ) → `[M] serve.is_for(card)` → ⑂ `Invited` → `knock` → `[M] current_name_of` → заявка `Who::LocalKey` → человек → `Taken::apply` → `Keys::approve`; `Approved` → `ToBridge` → `Children::pipe_for` (`[M] sweep`: простой, смена карточки, отзыв) → `Incoming::AgentClient` → `Asker::ByAddress` → `granted_for` минимум.

### Д-7. Местный агент: петля и подкоманда `1c-connect mcp`

- `listen::run` → `Bridge::of(Combo)` ⑂ база здесь → `Incoming::Local` → `Asker::Mine`; база там → `Toward::Channel` → `peer::pipe_calls` → `open_calls` → `[M] enrolled::route` → `McpOpen` той стороне (судит ЕЁ дверь).
- `ops_host::run_mcp`: `[M] Cfg::load` (строго) → `[M] gate_now` **один раз** → ⑂ `Bridge::ThatSide` → труба до порта / иначе `watch_mcp` тактом 200 мс: `mcp_tick` = `allow::read_with(connector_alive)` + лицензия + `Cfg::load` (отказ чтения → **последний годный снимок остаётся**, строка в журнал) + `Live::note_rights`.

### Д-8. Подкоманды командной строки (решение человека)

`main::run`: `[M] Cmd::Example` до каталога → `ensure_state` → `Cmd::Mcp` отдельно (Д-7) → ⑂ **строгое/терпимое чтение** по разряду команды (`read_only`: 13 команд терпимые; `serve`, `connect`, `install`, `uninstall`, `export`, `import` строгие) → `[M]` лицензия для `install/uninstall/export/import` → ⑂ по команде:
- `serve`/`connect`: `require_file` → `acquire` → `[M] gate_now` → `allow::write(true)` → `peer_wiring` → `door.answers(door::serves)` → сеанс. (В сборке с окном `serve` идёт в `gui::launch(Start::Serve)` — Д-9.)
- `code`/`dial`/`sync`/`guest`/`requests`/`allow`/`decline`/`peers`/`revoke`: **клиенты двери** — `door::ask` → живой экземпляр → `door::serves` → `issue_for` (`[M] codes::issue`: `no_code_note` — все непринимающие сочетания), `dial_for`, `sync_for`, `let_agent_in_for` (`[M] Combo::base_is_here`), `answer_for` (`Requests::answer` → `Taken::apply`), `peers_for`, `revoke_for` (⑂ карточка названа → `revoke_party_for` → `revoke_party_everywhere`; нет → `revoke_agent_for` → `revoke_allowed`).
- `use`: `switch_current` в файл; живое окно подхватит на показе (`adopt_cfg`).

### Д-9. Подъём окна: двойной щелчок, автозапуск `--tray`, `serve` в сборке с окном

`gui_launch`/`launch` → `launched(kit, start)`: `[M] require_file` только для `Start::Serve` → `Cfg::load_unchecked` (отказ разбора — `Err`, окно не откроется; находки терпятся) → `acquire` → `[M] gate_now` → `[M] serving_at_start(start, gate, autoconnect)` (`Serve` при запертом замке — отказ `refuse_to_serve`; окно — живёт с серым переключателем) → `set_off_reason` → `run`. **Своего отказа по находкам здесь нет** (снят в 6.3 как мера на недостижимом пути: `Start::Serve` доезжает только через строгое чтение `main::run`).

### Д-10. Переключатели и пункты окна/лотка

| Действие | Дорога | Меры |
|---|---|---|
| Переключатель/пункт «MCP» | `link::toggle_link` → `set_serving` (`allow::write`) → `start_session`/`stop_session` | `[M]` замок в `toggle_link` (запирает только включение); `tray::toggle_enabled` — вид |
| Режим «одна машина/есть вторая сторона» | `tray::apply_mode` → `write_mode` (`host_for_mode_change`: `local` ⇒ `base_here=true`) → `recycle_session` (`run_readiness`, `stop_session`, `should_raise_session(was_enabled, mode, gate)`) | `[M] mode_change_blocked`; `[M]` замок при подъёме |
| «Подключить агентов к…» | `tray::request_connect_agents` → `connect_agents_decision` (`Blocked`/`Needed`/`NeedsConfirm`) → `apply_connect_agents` → `connect_my_agents_to` (пишет `current`) → публикация → `recycle_session` | `[M] need::missing` |
| Профиль агентов | `gui::save::set_profile` → `base_for_card` → `grant_to_my_agents` → `allowed` окна → `Session::note_rights` | единственный писатель `Holder::Me` |
| Выдать код | `panel::issue_code` → `codes::issue` → `base_for_card` → `access::issue_code` (гасит прежние коды базы) | `[M] no_code_note` у единственной двери |
| Ответ на заявку | `save::answer_request` → `Requests::answer` → `Taken::apply` (гость → `let_in`; местный ключ → `approve`; партнёр → пишет разговор) → `codes.forget` на `Allow` | один писатель разрешения на обе руки |
| Отозвать сторону | `panel::revoke_party` → `revoke_party_everywhere` | один зов на обе кнопки |
| Отозвать агента | `panel::revoke_allowed` → `enroll::revoke_allowed` | развилка хранилищ по `Who` — одна |
| Пустить агента | `Peer::let_agent_in` → `Cmd::LetAgentIn` → `Door::open_for` | `[M]` база здесь — у двери (`open_now`), пункт меню не показывается у чужой базы; у команды свой пре-отказ `BASE_NOT_HERE` |
| Удалить карточку | `save::access_follows_delete`: `Book::forget`, `Partners::forget`, `access::forget_base` (запись, рёбра всех родов, коды, `working`), `Keys::forget` | четыре чистки одним местом; живые потоки режутся не здесь, а на следующем вопросе (`Admission` перечитывает карточки; `can` не находит базу) |

### Д-11. Перечитывание настроек на ходу

| Процесс | Дорога перечитывания | Замок на ней |
|---|---|---|
| Окно | `window` на показе → `adopt_cfg` → `Session::update_cfg`, `note_rights`; `save` → `refresh_gate` | `[M] refresh_gate`: защёлкивается (`was_open && enabled` → `douse_serving`), липкий повод `Ui::unreadable` сверху |
| Подкоманда `mcp` | `watch_mcp` → `mcp_tick` (`Cfg::load` строго) | `[—]` замок не пересчитывается; отказ чтения оставляет последний годный снимок; живёт только `allow`-признак + `connector_alive` |
| `serve` без окна, `connect` | `[—]` перечитывания нет вовсе | замок спрошен один раз при подъёме |

---

## 3. Точки ветвления: что до, что после

| Развилка | Где | Мера ДО (общая на обе половины) | Мера ПОСЛЕ (на одной половине) | Оценка |
|---|---|---|---|---|
| Первый кадр: `McpOpen` / `Folder*` / `Hello` | `peer::answering`, `answer_calls` | `Book::open`, `Machine::read` (снимок) | у каждой половины свой допуск: `Admission` / `live.admits`+дверь / `accepting` | Верно: вопросы разные. Снимок `Machine::read` живёт весь разговор зачисления (минуты) — читатель после развилки `mine_named` берёт его, перепроверка щели берёт диск; фейл-клоузд (см. §6). |
| Заявка / возврат (`Why`) | `enroll::accepting` | версия, `pile`, **`Mismatch::of_sides`** (починено 6.4), перечень `enrolled_to` | возврат: `aside`+`enrolled_to`; заявка: `awaiting`, `by_base`, `claim`, человек, `redeem` | Закрыто. Правильный образец: мера сошлась в точке, где обе дороги ещё одна. |
| Решение человека `Allow`/`Deny`/`NoAnswer`/обрыв | `accepting` | `claim`, `EnrollWait` | `redeem` / `burn_code` / код жив / `burn_code` | Три исхода на код названы; `Err` записи книги допуска ПОСЛЕ `redeem` оставляет ребро без записи допуска — сторона не вернётся (возврат требует `enrolled_to`), но видна отзыву (`parties` ∪ `book.of`). Фейл-клоузд. |
| Карточка нашлась / не нашлась в куче | `accepting` (после `by_base`) | `by_base` по обеим кучам | `aside` только в `else` | Верно: `aside` — слова, не мера; мера (`of_sides`) стоит выше. Это и была форма 2 до 6.4. |
| Гость знаком / незнаком | `guest::talk` | `admit` → `open_now` | незнакомцу: `seat_for`, `ask_about`; `one_call` спрашивает `open_now` на каждом потоке снова | Обе половины спрашивают `open_now`. Остаток — §4, Н-5. |
| `Asker` четырёх родов | `door::may`, `granted_for`, `may_project_files` | — | `Mine`: `Yes`/`Identity::Me`; `Admitted`: `alive && card`; `Unproven`/`ByAddress`: `NoAccess` в `may`, **минимум** в `granted_for` | Два ответа на «что можно неопознанному»: `may` говорит «ничего», `granted_for` — «чтение данных». Расхождение названо в коде как конечная точка; **форма 3 по устройству**, пока вызовы mcp-1c не судятся дверью. |
| Строгое / терпимое чтение | `main::run`, `launched`, `Machine::read_with`, `door::settings` | отказ разбора (`moved_*`, `role`) — у типа, один на всех | строгое: `refuse_on_read_notes`; терпимое: `stale_prohibition` → `cold_gate` | Ruling владельца: два вопроса, не порода. Остаток — §4, Н-3. |
| Карточка текущая / не текущая | `Admission` (4-й вопрос), `http::verdict`, `sweep` | `Serve::is_for` одна | обмен папкой НЕ спрашивает нарочно | Названо у `door::may`. |
| База здесь / там у ребра | `access::reach_of`, `from_live`, `can` (`Working::Mine`/`Theirs`) | `Connection::base_is_here()` | `Theirs` + `Identity::Key(k)`: только `k == owner` и только `ProjectFiles` | Верно. Две записи одной оси: `Connection::base_is_here()` (2 читателя в `access.rs`, `Serve::base_is_here`) и `Combo::of(c).base_is_here()` (`Machine::of`, `let_agent_in_for`, `run_mcp`) — сегодня равны; при сносе `mode` (6.5) обязаны остаться равными — см. §5. |

---

## 4. Найденные места трёх форм

Разряд ВЫШЕ формы: ни одно из найденных не расширяет доступ. Все — либо мера без дороги, либо мера, которая запирает не то, либо слово, лгущее человеку. Дыры с расширением чтением этого дерева не найдено — и это утверждение об отсутствии живёт ровно до того, кто проверит иначе (§6).

### Н-1. Форма 1 — `access::redeem`, ветвь `side == Side::WithBase`

- **Файл/функция:** `src/access.rs`, `redeem`.
- **Дорога:** единственный продуктовый зовущий — `enroll::accepting` (сито: `grep -rn "access::redeem(" src` → 1 вне тестов). Туда `side` доезжает только после `Mismatch::of_sides(WithBase, side)` — то есть ТОЛЬКО `WithAgents` (комментарий у самого места: «к этому месту `side` может быть только „с агентами“»).
- **Что открыто:** ничего. Ветвь гасит код и отвечает `Awaiting::Base` без ребра — для дороги, которой нет. Докстрока `redeem` («Сторона, держащая базу у СЕБЯ, ребра не получает — код просто гаснет… спрашивается ось ЗДЕСЬ») описывает несуществующее и зовёт сюда следующего автора: тот, кто заведёт новый зов `redeem` с другой стороны, получит молча сгоревший код без слов той стороне.
- **Что сделать:** снять довод `side` у `redeem` (и у `Book::enroll`, если останется один зовущий), либо закрыть ТИПОМ — принимать не `Side`, а ничего: пара одна. Это то же лечение, что у `Cards::pile` в 6.4.

### Н-2. Форма 1 — `enrolled::route`, фильтр `p.side == Side::WithBase`

- **Файл/функция:** `src/enrolled.rs`, `route(called, accepted)`.
- **Дорога:** зовущих 3 (`access::reach_of`, `peer::open_calls`, `peer::sync_folder`). Новых записей с `side = WithBase` не рождается: `book.enroll` зовётся только из `accepting` после отказа `of_sides`. Значит для карточки с базой здесь (у неё `called = None`) фильтр даёт `[]` → `NO_ROUTE` всегда.
- **Что открыто:** не расширение, а две вещи. (а) Владелец базы, нажав «Обменять папку» у принимающей карточки, читает «по этой карточке ещё не подключались» — неправда при живом подключении; дорога владелец→разработчик для папки закрыта фильтром, а не словами. (б) **Записи ПРЕЖНЕЙ сборки** с `side = WithBase` (пара B до 6.4) фильтр по-прежнему пропускает → `Route` к стороне, пара которой в модели больше не существует; `reach_of` даст `Working::Theirs(owner, base)` → `from_live` заведёт ребро `Theirs` с `allowed_by(true, project)` для карточки с базой ТАМ. Расширения относительно прежнего нет (так было и до 6.4), но мера читает две эпохи файла одним выражением — «довод, опирающийся на отсутствие».
- **Что сделать:** решить словами, нужен ли владельцу базы путь к папке разработчика; если нет — `route` для карточки с базой здесь обязан говорить своё («обмен начинает та сторона»), а не `NO_ROUTE`; записи `WithBase` в книге допуска — отвергать разбором по закону `moved_*`, а не читать.

### Н-3. Форма 3 — замок защёлкивается на одной дороге перечитывания из трёх

- **Файл/функция:** `src/gui/link.rs` `refresh_gate` (есть защёлка) против `src/ops_host.rs` `watch_mcp`/`mcp_tick` (перечитывает, замок не спрашивает) и `main::serve`/`connect` (не перечитывают).
- **Дорога:** человек дописывает в работающую программу запрет `write` (или иную находку чтения) руками. Окно: `adopt_cfg` → `refresh_gate` → `douse_serving` → `allow=false` → подкоманда `mcp` видит выключение через `allow::decide`. **Без окна** (стенд на `serve`, редактор на `mcp`): `mcp_tick` получает `Err` от `Cfg::load`, пишет «не перечитан», держит последний годный снимок и продолжает обслуживать, пока `allow`-признак говорит «on» и `connector_alive`; `serve` не перечитывает вовсе.
- **Что откроется:** сегодня — ничего нового: предмет замка (`stale_prohibition`) больше не право, а находка; ребёнок пересобирается по правам (`note_rights`), не по замку. Но комментарий у `cold_gate` («Условие в замке защёлкивается само — `gui::link::refresh_gate`… второго места, где это надо было бы помнить, не заводится») **верен только для окна**, и следующий, кто положит в `cold_gate` условие с настоящей ценой, получит замок, который безоконные дороги не слышат.
- **Что сделать:** либо вынести «перечитал — пересчитай замок» к единственному месту перечитывания (`session::Live::set`), либо вписать у `cold_gate` правду: защёлка есть у окна, у `mcp`/`serve` замок — одноразовый. Ruling `main.rs:305` (журнал) этого не покрывает: там про отказ команды, здесь про живой процесс.

### Н-4. Два ответчика на «годно ли доказательство» — `door::may` и `door::granted_for`

- **Файл/функция:** `src/door.rs`, обе функции повторяют `!proof.alive() || proof.card() != card`.
- **Сито:** `grep -rn "proof.alive()" src --include=*.rs` → 2 продуктовых (обе в `door.rs`) + 2 в пробах `peer.rs`. Докстрока `may`: «оба условия проверяются здесь, и больше нигде» — **ложно** (седьмое ложное «больше нигде» на ветке).
- **Что открыто:** сегодня ничего — выражения равны. Разойдутся при первом новом условии у `Admitted` (например, `we_dialled`, или проверка «карточка всё ещё принимающая»): одно место получит его, другое — нет, и ребёнок mcp-1c родится по доказательству, которое `may` уже не признаёт (или наоборот).
- **Что сделать:** одна функция `Admitted::vouches_for(card) -> Option<Identity>` (закрытие типом: `Identity::Key` достаётся только через неё), оба зовущих — через неё; докстроку поправить числом.

### Н-5. Форма 2 — `guest::Door::admit` сворачивает «не знаю» в «нет», и дальше идёт дорога незнакомца

- **Файл/функция:** `src/guest.rs`, `admit` (через `Guests::allowed`) → `talk` (`no == NotAllowed && open_now().is_ok()` → `seat_for` → `ask_about`).
- **Дорога:** разрешённый гость стучится в полсекунды, пока файл гостей под чужим замком (`peers` из консоли, тик окна, такт сторожа соседнего гостя). `allowed` → `false` → разговор идёт дорогой НЕЗНАКОМЦА: занимается место ждущего, человеку показывается заявка о госте, которого он уже пустил; «Разрешить» зовёт `let_in` → `accepting = None` — закрывает приём, открытый, возможно, для другого.
- **Что открыто:** не расширение (фейл-клоузд), но различение «не знаю/нет» сделано на ветви предела (`gated`, `is_allowed`) и у сторожа отзыва (`until_revoked`), а у входа в знакомство — нет: мера стоит на одной из трёх дорог чтения того же списка.
- **Что сделать:** `admit` отвечать тремя исходами (`Guests::is_allowed`): на `Err` — не знакомиться и не отказывать словами «не разрешали», а подождать такт, как ждёт `until_allowed`.

### Н-6. Два ответчика на «что можно стороне»: слово провода/журнала и ребро

- **Файл/функция:** `src/peer.rs` `Machine::of` (`Card::write = to_a_party(project) ∋ WriteData`) и `answering`/`one_round` (`«подключено, {access_word(write)}»`) против `src/access.rs` `redeem` (ребро несёт `allowed`, скопированный с кода в миг гашения) и `can`.
- **Дорога:** (а) владелец меняет `project` у карточки после зачисления — ребро хранит прежний набор, провод и журнал объявляют новый; (б) сторона с ребром `Paused` (половина незавершённого отзыва: `deny_party` прошёл, `book.revoke` отказал) или вовсе без ребра (зачислена прежней сборкой) **возвращается** (Д-1, половина «возврат» книгу рёбер не спрашивает) и на обеих машинах пишется «подключено, чтение и запись», а дверь на каждом вызове отвечает `Paused`/`NoAccess`.
- **Что открыто:** права — ничего; слово — ложь человеку на обоих концах, причём ровно в случае, когда он только что нажал «отозвать» и получил ошибку.
- **Что сделать:** слово о праве на возврате брать у ребра (`AccessBook::granted` → `can` по `Identity::Key(peer)`) либо честно говорить «подключено» без слова о записи там, где ребро не спрошено. Это тот же разряд, что `Card::write` у `hello_ok`: один носитель слова, другой — права.

### Что проверено и НЕ оказалось формой (чтобы не искали заново)

- `enroll::accepting`, фильтр `seen.filter(|p| p.side == side)` на возврате — выглядит формой 1 (все новые записи `WithAgents`), но для записей ПРЕЖНЕЙ сборки с `WithBase` он отказывает, то есть фейл-клоузд на старом файле. Оставить до сноса книги допуска.
- `access::can`, ветвь `Holder::Awaited => NoAccess` — недостижима по ключу, стоит ради запрета `_`; это полнота типа, не мера.
- `granted_for`, ветвь `Working::Theirs => Err` для `Unproven|ByAddress` — недостижима (гость и адрес поднимаются только при базе здесь); та же полнота.
- `answering`: снимок `Machine::read` живёт до конца решения человека (минуты); переключение/удаление карточки в это время ловится перепроверкой `enrolled_to` с диска и `Admission`, перечитывающим карточки, — фейл-клоузд.
- `deny_party`/`revoke_party`: молчаливое `return` без записи базы — ребра без записи базы не бывает (`redeem` требует `ours == Some(base)`, `forget_base` снимает оба).

---

## 5. Сторожевые числа (сито и значение на 29.12.2026)

| Утверждение | Команда | Число |
|---|---|---|
| Право на вызов спрашивает одна книга | `grep -rn "\.can(" src --include=*.rs` без тестов | 2 (`door::may`, `door::granted_for`) |
| Ребро стороны рождает одно место | `grep -rn "EdgeRow::Party {" src/access.rs` в продукте | 2: `redeem` (Acts) и `deny_party` (Paused, пустой набор) |
| Доказательство допуска рождает одно место | `grep -rn "Admitted {" src/peer.rs` без тестов | 1 (`Live::admits`) |
| Отзыв стороны — один зов | `grep -rn "revoke_party_everywhere(" src` без тестов | 2 зовущих, 1 определение |
| Защёлка замка | `grep -rn "refresh_gate(" src` | 3 зовущих (`facts`, `link::mark_unreadable`, `save`), все в окне |
| Читатели оси «база здесь» | `grep -rn "base_is_here()" src --include=*.rs` без тестов | `Connection::` — `access::reach_of`, `from_live`, `Serve::base_is_here`, `Open::base_is_here`→; `Combo::` — `Machine::of`, `door::let_agent_in_for`, `run_mcp` (через `Bridge::of`) |
| Рычаг «приостановить» у человека | `grep -rn "pause_party(\|resume_party(" src` без тестов | 0 |
| Старые пары в книге допуска | `grep -rn "Side::WithBase" src --include=*.rs` без тестов | `access::redeem` (Н-1), `enrolled::route` (Н-2), `peer::one_round` (объявление своей стороны), `wire::Side::other` |

---

## 6. Приём проверки: «на какой дороге стоит мера» — до написания кода

Исполнителю без обзора. Делается на бумаге за десять минут, до первой строки.

1. **Назови вопрос одним словом** из §1 (кто это / можно ли вообще / что можно / не отозван / не приостановлен). Если вопрос не ложится ни в одну строку — это новый вопрос, и ему нужен новый ЕДИНСТВЕННЫЙ ответчик, а не ветка у чужого.
2. **Найди ответчика в §1 и посчитай его зовущих `grep`-ом.** Число ставь в комментарий у зова. Если твоя правка добавляет второго ответчика на тот же вопрос — остановись: это главный разряд дефектов ветки.
3. **Нарисуй дорогу от входа (§2) до места меры стрелками и отметь КАЖДУЮ развилку `⑂`** по дороге. Развилки — это `match` по кадру/`Why`/`Asker`/`Decision`, `if let Some … else`, `cfg(feature)`, выбор строгого/терпимого чтения, «окно/без окна».
4. **Для каждой развилки задай три вопроса — это и есть три формы:**
   - *Достижима ли вообще ветвь, где стоит мера?* Пройди граф зовущих ВВЕРХ до входа: если на каждом пути вверх уже стоит отказ на тот же вопрос — мера на дороге, которой нет (форма 1). Сними её или замени закрытием типом.
   - *Стоит ли мера в ветви НЕУДАЧИ (`else`, `None =>`, `Err =>`)?* Тогда спроси: а в ветви удачи тот же вопрос отвечен? Если нет — форма 2. Мера обязана стоять ДО `if`, на входе, а в ветвях остаются только СЛОВА.
   - *Проходят ли через меру ВСЕ половины развилки?* Для каждой половины назови функцию, где этот вопрос отвечен на ней. Нет функции для какой-то половины — форма 3. Лечение одно: мера переезжает выше развилки, в точку, где дороги ещё одна (образец — `Mismatch::of_sides` в `accepting`).
5. **Проверь отсутствие, на которое опирается довод.** Если правка верна потому, что «такого значения не бывает» (нет записей `WithBase`, нет второго зовущего, `None` не приходит) — назови, кто это отсутствие ЗАПОЛНИТ: старый файл, новая дорога, другая сборка. Довод, стоящий на отсутствии, оформляй либо отказом разбора (`moved_*`), либо типом, который значение не выражает.
6. **Прогони дорогу по строке таблицы §3 «Мера ДО / Мера ПОСЛЕ».** Всё, что стоит в столбце «после», обязано отвечать на вопрос, которого ДО развилки ещё не существовало (разные `Asker`, разные кадры). Если вопрос был уже до развилки — мера стоит не там.
7. **Числа «единственный», «больше нигде», «здесь и только здесь» — только с `grep` в той же строке.** В дереве семь раз из семи проверенных такие слова были ложью (седьмая — Н-4).

Пробы ЭТОГО не ловят: код в каждой форме верен. Ловит граф зовущих, нарисованный до правки, и повторённый после.

---

## 7. Что не проверяется чтением (и кому мерить живьём)

- Срабатывает ли `Watch::drop` раньше, чем новый `McpOpen` на том же канале, при `abort` круга — порядок полей сторожится только строкой комментария.
- Доезжает ли отказ `serve`/`connect` при строгом чтении до журнала задачи планировщика (ruling `main.rs:305`, замер заказан, по коду — `journal::record_stop` зовётся).
- Поведение `enrolled::route` на живом файле прежней сборки с записями `WithBase` (Н-2б) — нужен файл до 6.4.
- Гонка Н-5 — нужен занятый замок файла гостей в момент стука разрешённого; на одной машине воспроизводится `peers` в цикле.
- Что меняет исполнитель десятой задачи в `enroll.rs`/`peer.rs`/`codes.rs` прямо сейчас: карта снята с `54b89a6` плюс незакоммиченная правка; строки Н-1 и Н-2 в правке не тронуты (по `git diff --stat`: `access.rs`, `enrolled.rs` не в списке).
