mod audio;
mod commands;
mod documents;
mod flow;
mod history;
mod holdkey;
mod pill;
mod player;
mod recordings;
mod report;
mod secrets;
mod settings;
mod shortcuts;
mod state;
mod system;
mod tray;
mod updates;
mod window;

use state::AppState;
use tauri::{Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| window::show_main(app)))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            secrets::init(dir.clone());
            app.manage(AppState::load(dir));
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            // The overlay is see-through around the pill; clicks pass to the app underneath, except
            // on the pill itself, which `pill` looks after.
            if let Some(overlay) = app.get_webview_window("overlay") {
                let _ = overlay.set_ignore_cursor_events(true);
            }
            tray::create(app.handle())?;
            let shortcut_failed = shortcuts::register(app.handle()).is_err();
            holdkey::start(app.handle(), app.state::<AppState>().settings().hold_key);
            flow::write_waiting(app.handle().clone());
            flow::housekeeping(app.handle().clone());
            updates::start(app.handle());
            if shortcut_failed || !app.state::<AppState>().settings().onboarded {
                window::show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    window::hide_main(window.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_view,
            commands::documents,
            commands::create_document,
            commands::save_document,
            commands::delete_document,
            commands::set_write_target,
            commands::write_talk,
            commands::export_document,
            commands::save_settings,
            commands::set_key,
            commands::models,
            commands::history,
            commands::stats,
            commands::delete_entry,
            commands::fix_entry,
            commands::learned,
            commands::usage,
            commands::install_update,
            commands::pill_areas,
            commands::drag_pill,
            commands::drop_pill,
            commands::write_in,
            commands::preview_report,
            commands::save_report,
            commands::retry_entry,
            commands::play_recording,
            commands::unfinished,
            commands::microphones,
            commands::clear_history,
            commands::copy_text,
            commands::ask_permission,
            commands::hide_window,
            commands::overlay_ready,
            commands::transcribe_note,
            commands::read_text,
            commands::stop_reading,
        ])
        .run(tauri::generate_context!())
        .expect("Talk Am failed to start");
}
