use std::time::Instant;

use anyhow::Context;
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::Response;
use tauri::{AppHandle, State};

use crate::automation::{AppSettings, AutomationStatus, Slot};
use crate::install::{self, Installer};
use crate::power;
use crate::settings::TorrentSettings;
use crate::torrents::{to_message, AppState, TorrentOptions, TorrentView};

#[tauri::command]
pub async fn installer() -> Option<Installer> {
    install::installer()
}

#[tauri::command]
pub async fn applications_icon() -> Result<Response, String> {
    install::applications_icon()
        .map(Response::new)
        .map_err(to_message)
}

#[tauri::command]
pub async fn install() -> Result<(), String> {
    spawn_blocking(install::install)
        .await
        .map_err(|error| error.to_string())?
        .map_err(to_message)
}

#[tauri::command]
pub async fn open_installed(app: AppHandle) -> Result<(), String> {
    spawn_blocking(move || install::open_installed(&app))
        .await
        .map_err(|error| error.to_string())?
        .map_err(to_message)
}

#[tauri::command]
pub async fn add_torrent(path: String, state: State<'_, AppState>) -> Result<(), String> {
    state.add(&path).await.map_err(to_message)
}

#[tauri::command]
pub async fn add_link(link: String, state: State<'_, AppState>) -> Result<(), String> {
    state.add_link(&link).await.map_err(to_message)
}

#[tauri::command]
pub async fn list_torrents(state: State<'_, AppState>) -> Result<Vec<TorrentView>, String> {
    state.list(Slot::now()).map_err(to_message)
}

#[tauri::command]
pub async fn pause_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .set_paused(&info_hash, true, Slot::now())
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn resume_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .set_paused(&info_hash, false, Slot::now())
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn move_torrent(
    info_hash: String,
    index: usize,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .move_to(&info_hash, index, Slot::now())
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

#[tauri::command]
pub async fn app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.app_settings().map_err(to_message)
}

#[tauri::command]
pub async fn update_app_settings(
    settings: AppSettings,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let action = settings.after_downloads;
    spawn_blocking(move || power::check(action))
        .await
        .map_err(|error| error.to_string())?
        .and_then(|()| state.set_app_settings(&settings))
        .map_err(to_message)
}

#[tauri::command]
pub async fn automation_status(state: State<'_, AppState>) -> Result<AutomationStatus, String> {
    state.automation_status(Instant::now()).map_err(to_message)
}

#[tauri::command]
pub async fn cancel_after_downloads(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_countdown();
    Ok(())
}
