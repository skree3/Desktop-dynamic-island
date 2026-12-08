//! Раскладка клавиатуры и Caps Lock.
//! Раскладка берётся у потока активного окна (у каждого окна она своя), а
//! переключение отправляется окну с клавиатурным фокусом в foreground-потоке.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_CAPITAL,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, PostMessageW, GUITHREADINFO, WM_INPUTLANGCHANGEREQUEST};

use crate::core::error::{AppError, AppResult};

/// Поток настоящего фокусного поля ввода. При активном острове фокус может
/// оставаться у приложения за ним, поэтому используем foreground input thread.
fn target_window() -> Option<HWND> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        if tid == 0 || pid == std::process::id() {
            return None;
        }
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let _ = GetGUIThreadInfo(tid, &mut info);
        let focus = if !info.hwndFocus.is_invalid() { info.hwndFocus } else { fg };
        (IsWindow(Some(focus)).as_bool()).then_some(focus)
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
    // Пусть Windows и целевое приложение применят HKL_NEXT по своим правилам.
    unsafe { PostMessageW(Some(hwnd), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(1)) }.map_err(|e| AppError::system(e.message()))?;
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
