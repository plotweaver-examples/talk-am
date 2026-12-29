//! New versions: downloaded quietly, and installed only when nobody is talking.

use crate::state::{AppState, Session};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_CHECK: Duration = Duration::from_secs(45);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// Nobody has talked for this long, so restarting won't be noticed.
const QUIET_FOR: Duration = Duration::from_secs(10 * 60);

/// A version that is downloaded and checked, waiting to be installed.
pub struct Ready {
    update: Update,
    file: Vec<u8>,
}

/// Whether this build can update itself. The public key goes in `tauri.conf.json` once there
/// is one to sign releases with.
pub fn can_update(app: &AppHandle) -> bool {
    let plugin = app.config().plugins.0.get("updater");
    !cfg!(debug_assertions) && plugin.and_then(|p| p["pubkey"].as_str()).is_some_and(|key| !key.is_empty())
}

pub fn start(app: &AppHandle) {
    if !can_update(app) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        let mut checked: Option<Instant> = None;
        loop {
            if checked.is_none_or(|at| at.elapsed() >= CHECK_EVERY) {
                checked = Some(Instant::now());
                // No internet, or no newer version. Both are looked at again later.
                let _ = download(&app).await;
            }
            let state = app.state::<AppState>();
            let window_open = app.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false));
            let quiet = state.last_talk.lock().unwrap().elapsed() >= QUIET_FOR;
            if state.settings().auto_update && quiet && !window_open {
                let _ = install(&app);
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    });
}

async fn download(app: &AppHandle) -> tauri_plugin_updater::Result<()> {
    let state = app.state::<AppState>();
    let Some(update) = app.updater()?.check().await? else { return Ok(()) };
    if version_ready(app).as_deref() == Some(update.version.as_str()) {
        return Ok(());
    }
    let file = update.download(|_, _| {}, || {}).await?;
    *state.update.lock().unwrap() = Some(Ready { update, file });
    let _ = app.emit("settings", ());
    Ok(())
}

/// The version waiting to be installed, if any.
pub fn version_ready(app: &AppHandle) -> Option<String> {
    app.state::<AppState>().update.lock().unwrap().as_ref().map(|ready| ready.update.version.clone())
}

/// Installs the waiting version and starts it. Does nothing while Talk Am is being used.
pub fn install(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !matches!(*state.session.lock().unwrap(), Session::Idle) || !state.rewriting.lock().unwrap().is_empty() {
        return Err("Talk Am is busy. Try again when it has finished writing.".into());
    }
    let Some(ready) = state.update.lock().unwrap().take() else { return Err("There is no update waiting.".into()) };
    ready.update.install(&ready.file).map_err(|_| "The update could not be installed. Talk Am will try again later.".to_string())?;
    // On Windows the installer closes Talk Am and starts the new version, so this is for Macs.
    app.restart();
}
