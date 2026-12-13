//! Раскладка клавиатуры и Caps Lock.
//! Раскладка берётся у потока активного окна (у каждого окна она своя), а
//! переключение отправляется окну с клавиатурным фокусом в foreground-потоке.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardLayoutList, SendInput, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_CAPITAL,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, PostMessageW, GUITHREADINFO, WM_INPUTLANGCHANGEREQUEST};

use crate::core::error::{AppError, AppResult};

// Щелчок по кнопке острова может забрать фокус. Проверяем и HWND, и владельца
// последнего внешнего окна, так как Windows повторно использует дескрипторы.
static LAST_OTHER: std::sync::Mutex<Option<(isize, u32)>> = std::sync::Mutex::new(None);

fn target_window() -> Option<HWND> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        if tid == 0 { return None; }
        if pid == std::process::id() {
            let (raw, owner) = (*LAST_OTHER.lock().ok()?)?;
            let last = HWND(raw as _);
            return (GetWindowThreadProcessId(last, Some(&mut pid)) != 0 && pid == owner).then_some(last);
        }
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let _ = GetGUIThreadInfo(tid, &mut info);
        let focus = if !info.hwndFocus.is_invalid() { info.hwndFocus } else { fg };
        if !IsWindow(Some(focus)).as_bool() || GetWindowThreadProcessId(focus, Some(&mut pid)) == 0 { return None; }
        *LAST_OTHER.lock().ok()? = Some((focus.0 as isize, pid));
        Some(focus)
    }
}

/// Двухбуквенный код языка: 0x0419 → «RU».
fn lang_code(langid: u16) -> String {
    let mut buf = [0u16; 16];
    let n = unsafe { GetLocaleInfoW(langid as u32, LOCALE_SISO639LANGNAME, Some(&mut buf)) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..(n as usize - 1)]).to_uppercase()
    } else {
        format!("{langid:04X}")
    }
}

/// Текущая раскладка активного окна.
pub fn layout() -> Option<String> {
    let hwnd = target_window()?;
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        if tid == 0 { return None; }
        let hkl = GetKeyboardLayout(tid);
        let langid = (hkl.0 as usize & 0xffff) as u16;
        (langid != 0).then(|| lang_code(langid))
    }
}

pub fn caps() -> bool {
    unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 }
}

/// Следующая раскладка в активном окне.
pub fn next_layout() -> AppResult<()> {
    let hwnd = target_window().ok_or_else(|| AppError::unsupported("нет активного окна для смены раскладки"))?;
    // WM_INPUTLANGCHANGEREQUEST принимает дескриптор установленной раскладки.
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if tid == 0 { return Err(AppError::unsupported("окно закрыто")); }
    let current = unsafe { GetKeyboardLayout(tid) };
    let count = unsafe { GetKeyboardLayoutList(None) };
    let mut list = vec![HKL::default(); count.max(0) as usize];
    let loaded = unsafe { GetKeyboardLayoutList(Some(&mut list)) };
    list.truncate(loaded.max(0) as usize);
    if list.len() < 2 { return Err(AppError::unsupported("нужно установить вторую раскладку")); }
    let next = list.iter().position(|&h| h == current).map_or(0, |i| (i + 1) % list.len());
    unsafe { PostMessageW(Some(hwnd), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(list[next].0 as isize)) }.map_err(|e| AppError::system(e.message()))?;
    Ok(())
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk), wScan: 0x3a, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 },
        },
    }
}

/// Переключает Caps Lock так же, как нажатие клавиши.
pub fn toggle_caps() -> AppResult<()> {
    let inputs = [key(VK_CAPITAL.0, false), key(VK_CAPITAL.0, true)];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(AppError::system("система не приняла нажатие Caps Lock"));
    }
    Ok(())
}
