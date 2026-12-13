//! События сеанса для приветствия. При запуске приветствие показывает сам
//! интерфейс после загрузки настроек и первого отображения окна.

use crate::core::state::Shared;
use std::sync::Arc;

pub fn start(st: &Shared) {
    let st = st.clone();
    let cb = Arc::new(move |reason: &'static str| {
        let st = st.clone();
        tauri::async_runtime::spawn(async move {
            // Даём системе время показать рабочий стол после сна.
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            if st.with_settings(|s| s.appearance.greeting) && !st.game_mode_active() {
                st.events.emit("island://greet", reason);
            }
        });
    });
    #[cfg(windows)]
    crate::platform::os::session::watch(move |r| cb(r));
    #[cfg(target_os = "linux")]
    tauri::async_runtime::spawn(crate::platform::os::session::watch(cb));
}
