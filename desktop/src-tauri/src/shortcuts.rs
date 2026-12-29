use crate::flow;
use crate::state::{AppState, Mode, Session};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const ESCAPE: &str = "Escape";

/// What a shortcut does when it goes down and when it comes up.
type Action = Box<dyn Fn(&AppHandle, ShortcutState) + Send + Sync>;

/// For shortcuts that type something: their own keys have to be up first.
fn on_release(action: impl Fn(&AppHandle) + Send + Sync + 'static) -> Action {
    Box::new(move |app, state| {
        if state == ShortcutState::Released {
            action(app);
        }
    })
}

/// Registers every shortcut from the settings, replacing any before.
pub fn register(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let result = try_register(app, &state);
    *state.shortcut_error.lock().unwrap() = result.clone().err();
    result
}

fn try_register(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let settings = state.settings();
    let shortcuts = app.global_shortcut();
    // Only these ones. Esc has its own turn in `sync_escape`, and touching it here could make
    // the two wait for each other.
    let mut registered = state.shortcuts.lock().unwrap();
    for keys in registered.drain(..) {
        let _ = shortcuts.unregister(keys.as_str());
    }
    let mut all: Vec<(String, Action)> = vec![
        (settings.dictate_shortcut, Box::new(|app, state| talk(app, state, Mode::Dictate))),
        (settings.command_shortcut, Box::new(|app, state| talk(app, state, Mode::Command))),
        (settings.read_shortcut, Box::new(|app, state| talk(app, state, Mode::Read))),
        (settings.paste_shortcut, on_release(flow::paste_last)),
        (settings.swap_shortcut, on_release(flow::swap_last)),
    ];
    for command in settings.commands.into_iter().filter(|c| !c.shortcut.is_empty()) {
        let name = command.name.clone();
        all.push((command.shortcut, on_release(move |app| flow::run_saved(app, &name))));
    }
    for (keys, action) in all {
        if registered.contains(&keys) {
            return Err(format!("{keys} is used twice in Talk Am. Pick another shortcut."));
        }
        let action = Arc::new(action);
        shortcuts
            .on_shortcut(keys.as_str(), move |app, _, event| {
                let action = action.clone();
                on_main_thread(app, move |app| action(app, event.state()));
            })
            .map_err(|_| format!("{keys} is already used by another app. Pick another shortcut in Settings."))?;
        registered.push(keys);
    }
    Ok(())
}

fn talk(app: &AppHandle, state: ShortcutState, mode: Mode) {
    match state {
        ShortcutState::Pressed => flow::pressed(app, mode),
        ShortcutState::Released => flow::released(app, mode),
    }
}

/// Shortcuts are handled on the main thread on every platform, because the work touches windows.
fn on_main_thread(app: &AppHandle, action: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || action(&handle));
}

/// Takes the Esc key while there is something to cancel, and gives it back after, so Esc keeps
/// working everywhere else. Runs on its own thread because taking a key waits for the main one.
pub fn sync_escape(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut taken = state.escape_taken.lock().unwrap();
        let wanted = !matches!(*state.session.lock().unwrap(), Session::Idle);
        if wanted == *taken {
            return;
        }
        let shortcuts = app.global_shortcut();
        if wanted {
            *taken = shortcuts
                .on_shortcut(ESCAPE, |app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        on_main_thread(app, flow::dismiss);
                    }
                })
                .is_ok();
        } else {
            let _ = shortcuts.unregister(ESCAPE);
            *taken = false;
        }
    });
}
