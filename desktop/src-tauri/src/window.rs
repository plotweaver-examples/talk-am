use crate::state::AppState;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder};

/// A hidden window still uses a lot of memory, so after this long it is closed for real. Any
/// writing in it has been saved long before then.
const CLOSE_AFTER: Duration = Duration::from_secs(60);

/// Goes up each time the window is shown or hidden, so an old timer knows it is out of date.
static CHANGE: AtomicU64 = AtomicU64::new(0);

/// Shows the main window, making it first when it isn't there. On macOS the app also takes a
/// Dock icon while it is open.
pub fn show_main(app: &AppHandle) {
    CHANGE.fetch_add(1, Ordering::Relaxed);
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(window) = app.get_webview_window("main") {
        return bring_forward(&window);
    }
    // Making a window from the main thread can hang on Windows.
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main") else { return };
        let made = WebviewWindowBuilder::from_config(&app, config).and_then(|builder| builder.build());
        // Two requests at once: the other one made it.
        if let Some(window) = made.ok().or_else(|| app.get_webview_window("main")) {
            bring_forward(&window);
        }
    });
}

fn bring_forward(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Hides the main window. Talk Am keeps running in the menu bar or system tray.
pub fn hide_main(app: &AppHandle) {
    let change = CHANGE.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CLOSE_AFTER).await;
        if CHANGE.load(Ordering::Relaxed) != change {
            return;
        }
        if let Some(window) = app.get_webview_window("main") {
            // A dictation still being written for the open document now goes to its end.
            *app.state::<AppState>().write_target.lock().unwrap() = None;
            let _ = window.destroy();
        }
    });
}
