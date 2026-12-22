//! Состояние окна, разложенное по сущностям GPUI.
//!
//! Зачем это вообще: `App::global` (`gpui-pre/src/app.rs`) — поиск по карте
//! типов и больше ничего, в `accessed_entities` он не пишет. GPUI отслеживает
//! зависимость кадра ТОЛЬКО от сущностей (`detect_accessed_entities`), и
//! состояние, лежащее в глобале голыми полями, не регистрируется никак:
//! изменив поле, окно физически не может узнать, какой вид от него зависел.
//! Отсюда и было в продукте 55 `cx.refresh_windows()` против 7 `cx.notify()`
//! — окно перерисовывало себя целиком, потому что иначе не умело.
//!
//! Числа названы ПРОШЕДШИМ временем нарочно: это счёт на НАЧАЛО работы, а не
//! сегодняшний. Настоящим временем он устаревал бы на каждой задаче фазы, и
//! правка этой строки стала бы обязанностью каждого следующего исполнителя
//! (находка ревью задачи 2). Сегодняшний счёт каждый считает сам, одной
//! командой: `grep -c 'cx.refresh_windows()'` и `grep -c 'cx.notify()'` по
//! продуктовой части `src/gui`.
//!
//! **Счёт этот доведён до нуля** (задача 6): `cx.refresh_windows()` в продукте
//! `gui` не осталось ни одного, и держит это не договорённость, а проба —
//! `tests::the_window_is_never_refreshed_wholesale`. Переехало пять групп —
//! журнал, связь, готовность, зачисление и вид окна, — а в `Ui` остались одни
//! ручки (комплект, настройки, трей, окно, узел, канал): поля, которое
//! рисуется само, там больше нет.
//!
//! Выселять глобал при этом не надо: `EntityMap::read_inner` кладёт сущность
//! в `accessed_entities` при ЛЮБОМ чтении, неважно, как получен дескриптор.
//! Значит достаточно, чтобы поля `Ui` стали `Entity<T>` вместо голых данных:
//! `cx.global::<Ui>()` продолжает работать везде, где работал, а
//! `ui.journal.read(cx)` в отрисовке регистрирует настоящую зависимость.

pub mod enroll;
pub mod facts;
pub mod journal;
pub mod link;
pub mod view;

pub use enroll::{enrollment, enrollment_change, enrollment_update, Enrollment, EnrollmentData};
pub use facts::{readiness, readiness_change, readiness_update, Facts, FactsData};
pub use journal::{Journal, JournalData};
pub use link::{conn, conn_change, conn_update, Link, LinkData};
pub use view::{view, view_change, view_update, View, ViewData};

#[cfg(test)]
mod tests;
