mod automation;
mod commands;
mod db;
mod file_kind;
mod install;
mod power;
mod queue;
mod schema;
mod settings;
mod torrents;

use std::time::{Duration, Instant};

use tauri::async_runtime::{block_on, spawn_blocking};
use tauri::{AppHandle, Manager};

use automation::{Slot, Step};
use torrents::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let installing = install::installer().is_some();
    let mut context = tauri::generate_context!();
    // The icon of the installer can be dragged while another app is in front, as in the Finder.
    context.config_mut().app.windows[0].accept_first_mouse = installing;
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            if installing {
                return Ok(());
            }
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let state = block_on(AppState::new(
                &data_dir.join("torrents.db"),
                app.path().download_dir()?,
            ))?;
            app.manage(state);

            let handle = app.handle().clone();
            spawn_blocking(move || check_permission(&handle));
            // A timer in the window would be slowed down while the window is hidden.
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                if let Err(error) = tick(&handle) {
                    handle.state::<AppState>().report(error);
                }
                std::thread::sleep(Duration::from_secs(1));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::installer,
            commands::applications_icon,
            commands::install,
            commands::open_installed,
            commands::add_torrent,
            commands::add_link,
            commands::list_torrents,
            commands::pause_torrent,
            commands::resume_torrent,
            commands::move_torrent,
            commands::remove_torrent,
            commands::reveal_torrent,
            commands::torrent_options,
            commands::update_torrent_settings,
            commands::app_settings,
            commands::update_app_settings,
            commands::automation_status,
            commands::cancel_after_downloads
        ])
        .run(context)
        .expect("error while running tauri application");
}

/// An update of the app can lose the permission to shut down. This asks for it again now, and not
/// when the downloads finish and nobody is there to answer.
fn check_permission(app: &AppHandle) {
    let state = app.state::<AppState>();
    let checked = state
        .app_settings()
        .and_then(|settings| power::check(settings.after_downloads));
    if let Err(error) = checked {
        state.report(error);
    }
}

fn tick(app: &AppHandle) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    match block_on(state.tick(Slot::now(), Instant::now()))? {
        Step::Wait => {}
        Step::CountdownStarted => {
            if let Some(window) = app.get_webview_window("main") {
                window.unminimize()?;
                window.set_focus()?;
            }
        }
        Step::Act => power::run(state.app_settings()?.after_downloads, app)?,
    }
    Ok(())
}
