//! Скругление углов флайаута средствами DWM (Windows). Зовётся из
//! `window::show_window`, один раз на каждое открытие окна — ровно там, где
//! то создаёт новый HWND. Внутри одного открытия второй раз не нужен: форма
//! окна после показа не меняется (решение владельца 9.11, см. `window.rs`).
//! Но окно закрывается и открывается заново на каждый показ из трея — и
//! каждое новое открытие зовёт `round_corners` заново, на свой новый HWND.
//!
//! Углы раньше резала не система, а прозрачность окна
//! (`WindowBackgroundAppearance::Transparent`): панель рисовала свой
//! скруглённый фон поверх прозрачной подложки — без неё из-под рамки
//! панели был бы виден квадратный opaque-угол окна. Этот свой радиус
//! панель с тех пор не держит вовсе — задача «оболочка» (план «Окно в
//! okta-ui») сняла и само место, где он красился (`panel::window_radius`
//! звать стало некому, и он снят вместе с пробой). Та
//! же прозрачность на Windows включала системную тень, и DWM перерисовывал
//! её на каждое движение окна — сам баг («Тень от окна зачем-то
//! перерисовывается. Она вообще не нужна», владелец, 22.12.2026). Своей
//! тени программа не рисует нигде.
//!
//! `DWMWA_WINDOW_CORNER_PREFERENCE` режет форму окна напрямую, без
//! прозрачности и без тени — тот же приём, которым на Windows рисует
//! скруглённые углы Zed (его декоратор зовут Delta): исходников нет,
//! повторяем по наблюдаемому поведению, а не по коду (решение владельца
//! 22.12.2026, там же — согласие на прямые углы, если DWM не сработает).

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};

/// Просит DWM скруглить углы окна. Дескриптора нет, DWM отказал или его нет
/// вовсе (старая Windows) — не беда: вызывающий пишет строку в журнал и
/// живёт с прямыми углами, владелец на них согласен. Падать из-за
/// украшения нельзя.
pub fn round_corners(window: &Window) -> Result<(), String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return Err("у окна нет Win32-дескриптора".to_string());
    };
    let hwnd = h.hwnd.get() as HWND;
    let preference = DWMWCP_ROUND;
    // SAFETY: hwnd — дескриптор только что открытого окна, `preference`
    // живёт до конца вызова, размер и адрес переданы верно.
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &preference as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&preference) as u32,
        )
    };
    if hr < 0 {
        return Err(format!("DwmSetWindowAttribute вернул {hr:#x}"));
    }
    Ok(())
}
