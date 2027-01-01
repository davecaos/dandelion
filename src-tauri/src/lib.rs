mod automation;
mod commands;
mod db;
mod discard;
mod file_kind;
mod install;
mod power;
mod queue;
mod schema;
mod settings;
mod torrents;

use std::time::{Duration, Instant};

use tauri::async_runtime::{block_on, spawn_blocking};
use tauri::{AppHandle, Manager, Url};
use tauri_plugin_deep_link::DeepLinkExt;

use automation::{Slot, Step};
use power::Awake;
use torrents::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let installing = install::installer().is_some();
    let mut context = tauri::generate_context!();
    // The icon of the installer can be dragged while another app is in front, as in the Finder.
    context.config_mut().app.windows[0].accept_first_mouse = installing;
    let builder = tauri::Builder::default();
    // It has to be the first plugin. macOS already sends the links to the app that is open.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Err(error) = show_window(app) {
            app.state::<AppState>().report(error);
        }
    }));
    builder
        .plugin(tauri_plugin_deep_link::init())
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

            if let Some(links) = app.deep_link().get_current()? {
                open_links(app.handle(), links);
            }
            let handle = app.handle().clone();
            app.deep_link()
                .on_open_url(move |event| open_links(&handle, event.urls()));

            let handle = app.handle().clone();
            spawn_blocking(move || check_permission(&handle));
            // A timer in the window would be slowed down while the window is hidden.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut awake = Awake::default();
                loop {
                    if let Err(error) = tick(&handle, &mut awake) {
                        handle.state::<AppState>().report(error);
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
            Ok(())
        })
        .invoke_handler(commands::handler())
        .run(context)
        .expect("error while running tauri application");
}

fn open_links(app: &AppHandle, links: Vec<Url>) {
    let state = app.state::<AppState>();
    for link in links {
        state.open_link(link.into());
    }
    if let Err(error) = show_window(app) {
        state.report(error);
    }
}

fn show_window(app: &AppHandle) -> anyhow::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize()?;
        window.set_focus()?;
    }
    Ok(())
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

fn tick(app: &AppHandle, awake: &mut Awake) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let tick = block_on(state.tick(Slot::now(), Instant::now()))?;
    if let Err(error) = awake.set(tick.keep_awake) {
        state.report(error);
    }
    match tick.step {
        Step::Wait => {}
        Step::CountdownStarted => show_window(app)?,
        Step::Act => power::run(state.app_settings()?.after_downloads, app)?,
    }
    Ok(())
}
