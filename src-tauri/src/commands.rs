use anyhow::Context;
use tauri::State;

use crate::settings::TorrentSettings;
use crate::torrents::{to_message, AppState, TorrentOptions, TorrentView};

#[tauri::command]
pub async fn add_torrent(path: String, state: State<'_, AppState>) -> Result<(), String> {
    state.add(&path).await.map_err(to_message)
}

#[tauri::command]
pub async fn list_torrents(state: State<'_, AppState>) -> Result<Vec<TorrentView>, String> {
    state.list().map_err(to_message)
}

#[tauri::command]
pub async fn pause_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state.set_paused(&info_hash, true).await.map_err(to_message)
}

#[tauri::command]
pub async fn resume_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .set_paused(&info_hash, false)
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn remove_torrent(
    info_hash: String,
    delete_files: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .remove(&info_hash, delete_files)
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn reveal_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    let path = state.first_entry(&info_hash).map_err(to_message)?;
    // Opening the path instead would run a torrent that is named like an app bundle.
    tauri_plugin_opener::reveal_item_in_dir(&path)
        .with_context(|| format!("showing {}", path.display()))
        .map_err(to_message)
}

#[tauri::command]
pub async fn torrent_options(
    info_hash: String,
    state: State<'_, AppState>,
) -> Result<TorrentOptions, String> {
    state.options(&info_hash).map_err(to_message)
}

#[tauri::command]
pub async fn update_torrent_settings(
    info_hash: String,
    settings: TorrentSettings,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .update_settings(&info_hash, settings)
        .await
        .map_err(to_message)
}
