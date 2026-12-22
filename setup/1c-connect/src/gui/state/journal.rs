//! Журнал окна как сущность GPUI: строки, счётчик непрочитанного и метки
//! «уже сказано».
//!
//! **Глобал СВОЙ, а не поле `Ui`.** Сущность рождается только из `&mut App`, и
//! положи мы её полем в `Ui`, подпись `Ui::for_test()` потребовала бы `cx` —
//! а её зовут 37 раз из десяти файлов (счёт измерен на задачу 6; «219 раз из
//! восьми файлов» тут стояло неверно), в том числе там, где журнала не
//! касаются вовсе. Отдельный глобал оставляет `Ui::for_test()` как была, а из
//! `Ui` эти восемь полей просто исчезают (за этим смотрит сторож состава в
//! `state/tests.rs`).
//!
//! Чтение в отрисовке — дескриптор сперва клонируется, потом читается, иначе
//! два заимствования `cx` разом:
//!
//! ```ignore
//! let j = cx.global::<Journal>().0.clone();
//! let lines = &j.read(cx).log;
//! ```
//!
//! **Вся работа журнала — методы `JournalData`, и `cx` ни одному из них не
//! нужен.** Это не украшение: ради того всё и затевается, чтобы решение
//! («растёт ли непрочитанное», «не сказано ли это уже») проверялось без
//! живого окна, а сущность только разносила весть о том, что оно изменилось.
//! Поэтому методы возвращают `bool` — «переменилось ли», — и `cx.notify()`
//! зовётся по этому ответу, а не наугад.

use super::super::{Line, Stamped};
use crate::cfg;
use crate::journal;
use common::kit::Kit;
use gpui_kit::{App, AppContext, Entity, Global};

/// Состояние журнала. Восемь полей, уехавших из `Ui`, — вместе с доводами, по
/// которым каждое из них там стояло.
pub struct JournalData {
    pub log: Vec<Stamped>,
    pub unread: usize,
    /// Повторять ли строку журнала в консоль. Да — только у `serve` (`Start::speaks_to_console`): его подняли из командной строки, и
    /// там сидит человек, которому исход обещан словами. У окна консоли нет вовсе, и `println!` ушёл бы в никуда.
    pub aloud: bool,
    /// Какие поля из `cfg.undecryptable` уже сказаны в журнал
    /// (`panel::undecryptable_line`, `adopt_cfg`) — отдельно от самого
    /// `cfg.undecryptable`, потому что окно перечитывает файл при каждом
    /// показе (`window::reread_and_recheck`): без этой метки один и тот же
    /// нерасшифрованный пароль сыпался бы в журнал на каждое открытие.
    /// Строка уходит заново только когда список меняется — пароль починили
    /// (список опустел) или испортился по-новому (другая машина, другая
    /// учётка).
    pub undecryptable_noted: Vec<cfg::Undecryptable>,
    /// Какие находки разбора (`cfg.read_notes`) уже сказаны в журнал — тем
    /// же приёмом и ровно по той же причине, что `undecryptable_noted`
    /// выше: окно перечитывает файл при каждом показе, и без метки «уже
    /// сказано» фраза про опечатку в `current` сыпалась бы в журнал на
    /// каждое открытие окна.
    pub read_notes_noted: Vec<String>,
    /// То же «уже сказано» для ушедших ключей файла (`cfg::Cfg::gone_keys`): фраза о них — сведение, и звучать ей положено один раз
    /// на загрузку, а не на каждый показ.
    pub gone_keys_noted: Vec<String>,
    /// Ключи карточек, о чьём сиротстве человеку уже сказали.
    ///
    /// Говорить об этом надо ОДИН раз, а не на каждом событии: книга
    /// перечитывается после каждого, что могло её переменить, и без памяти
    /// одна и та же строка легла бы в журнал десятки раз за вечер — тем же
    /// правилом живут находки чтения настроек рядом.
    pub orphans_noted: Vec<crate::cfg::CardId>,
    /// Состояние заглушки лицензии, о котором уже сказано в журнале. Решений
    /// на нём не принимают — и кнопки (`run_op`), и мост спрашивают часы
    /// заново; поле нужно только чтобы заметить смену под открытым окном и
    /// сказать о ней один раз, а не каждый тик.
    pub licence: crate::licence::State,
}

impl JournalData {
    /// Пустой журнал окна. `aloud` отдельным доводом: его знает только тот,
    /// кто поднял программу (`Start::speaks_to_console`).
    pub fn new(aloud: bool) -> Self {
        Self {
            log: Vec::new(),
            unread: 0,
            aloud,
            undecryptable_noted: Vec::new(),
            read_notes_noted: Vec::new(),
            gone_keys_noted: Vec::new(),
            orphans_noted: Vec::new(),
            licence: crate::licence::State::Valid,
        }
    }

    /// Строка в журнал: на диск, в консоль `serve`, в список окна и потолок
    /// `LOG_CAP`. `counts_as_unread` — растут ли непрочитанные (см.
    /// `note_line` против `note_line_seen`), `on_screen` — открыта ли прямо
    /// сейчас вкладка «Журнал» в живом окне.
    ///
    /// Текст приходит уже с заглавной (`log::capitalized`): так окно и файл
    /// `1c-connect.log` говорят одним текстом, и ставится она ДО записи на
    /// диск, которая происходит здесь.
    ///
    /// Возвращает `true` всегда: строка ложится в список при любом исходе
    /// склейки — склейка решает только судьбу бейджа, а не строки. Ответ
    /// нужен затем, чтобы зовущий не думал об этом сам.
    pub fn push(&mut self, kit: &Kit, line: Line, counts_as_unread: bool, on_screen: bool) -> bool {
        journal::write(kit, line.kind, &line.text);
        // `serve` поднят из командной строки, и всё, что ложится в журнал, человек там обязан прочесть сразу — тем же начертанием, что
        // в файле (`Kind::mark`, см. `gui::say_aloud`). Для окна `aloud` ложно: консоли у него нет.
        if self.aloud {
            println!("{:<2}{}", line.kind.mark(), line.text);
        }
        let stamp = journal::day_stamp();
        // Склеится ли строка с предыдущей — считаем ДО записи, тем же правилом,
        // каким ленту собирает `entries`: один вид, один текст и один день
        // (подпись дня, что встаёт на смене суток, склейку разрывает). Склеенный
        // повтор непрочитанного не прибавляет — иначе бейдж обещает пять новых
        // сообщений, а лента показывает одну строку «×5», то есть экран
        // расходится сам с собой (Important 5 ревью всей ветки, решение
        // ведущего: счёт по ЗАПИСЯМ, а не по строкам).
        let glued = self.log.last().is_some_and(|p| {
            p.line.kind == line.kind
                && p.line.text == line.text
                && (p.stamp.year, p.stamp.month, p.stamp.day) == (stamp.year, stamp.month, stamp.day)
        });
        self.log.push(Stamped { stamp, line });
        if self.log.len() > journal::LOG_CAP {
            let extra = self.log.len() - journal::LOG_CAP;
            self.log.drain(0..extra);
        }
        if counts_as_unread && !glued && !on_screen {
            self.unread += 1;
        }
        true
    }

    /// Человек смотрит на журнал — непрочитанных больше нет. `false`, когда
    /// их и так не было: кадр на обнуление нуля не нужен.
    pub fn mark_read(&mut self) -> bool {
        let had = self.unread != 0;
        self.unread = 0;
        had
    }

    /// «Очистить журнал» в меню вкладки. `false`, когда чистить было нечего.
    pub fn clear(&mut self) -> bool {
        let had = !self.log.is_empty() || self.unread != 0;
        self.log.clear();
        self.unread = 0;
        had
    }

    /// Сменился ли список нерасшифрованных полей с того, о чём уже сказано.
    /// Сравнивается с меткой «уже сказано», а НЕ с прежним
    /// `cfg.undecryptable`: тот на первом же показе совпал бы с новым (оба
    /// читают один и тот же файл) и строка не появилась бы никогда.
    pub fn note_undecryptable(&mut self, list: &[cfg::Undecryptable]) -> bool {
        if self.undecryptable_noted == list {
            return false;
        }
        self.undecryptable_noted = list.to_vec();
        true
    }

    /// То же «уже сказано» для находок разбора настроек.
    pub fn note_read_notes(&mut self, notes: &[String]) -> bool {
        if self.read_notes_noted == notes {
            return false;
        }
        self.read_notes_noted = notes.to_vec();
        true
    }

    /// То же «уже сказано» для ушедших ключей файла.
    pub fn note_gone_keys(&mut self, gone: &[String]) -> bool {
        if self.gone_keys_noted == gone {
            return false;
        }
        self.gone_keys_noted = gone.to_vec();
        true
    }

    /// Говорили ли уже о сиротстве этой карточки. `false` — говорили, и
    /// второй раз не надо.
    pub fn note_orphan(&mut self, key: crate::cfg::CardId) -> bool {
        if self.orphans_noted.contains(&key) {
            return false;
        }
        self.orphans_noted.push(key);
        true
    }

    /// Сменилось ли состояние срока с того, о чём уже сказано.
    pub fn note_licence(&mut self, state: crate::licence::State) -> bool {
        if self.licence == state {
            return false;
        }
        self.licence = state;
        true
    }
}

/// Глобал-держатель сущности. Поле одно и открытое: держать за ним метод
/// `get()` значило бы завести имя там, где и так всё видно.
pub struct Journal(pub Entity<JournalData>);

impl Global for Journal {}

impl Journal {
    /// Завести журнал в приложении. Зовётся один раз, рядом с `set_global` для
    /// `Ui`: оба глобала ставятся вместе, и второго места, где журнал
    /// рождается, нет.
    pub fn install(cx: &mut App, aloud: bool) {
        let data = cx.new(|_| JournalData::new(aloud));
        cx.set_global(Journal(data));
    }
}

#[cfg(test)]
mod tests;
