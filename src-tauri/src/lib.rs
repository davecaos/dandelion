mod commands;
mod db;
mod file_kind;
mod schema;
mod settings;
mod torrents;

use tauri::Manager;

use torrents::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let state = tauri::async_runtime::block_on(AppState::new(
                &data_dir.join("torrents.db"),
                app.path().download_dir()?,
            ))?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::add_torrent,
            commands::list_torrents,
            commands::pause_torrent,
            commands::resume_torrent,
            commands::remove_torrent,
            commands::reveal_torrent,
            commands::torrent_options,
            commands::update_torrent_settings
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
