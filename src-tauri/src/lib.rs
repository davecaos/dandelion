mod adapters;
mod commands;
mod domain;
mod torrents;

use std::time::{Duration, Instant};

use tauri::async_runtime::{block_on, spawn_blocking};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, RunEvent, Url, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_notification::NotificationExt;
use tokio::time::timeout;

use adapters::install;
use adapters::logging;
use adapters::login::{self, LoginItem};
use adapters::power::{self, Awake};
use domain::automation::{Slot, Step};
use torrents::AppState;

/// Shorter than the time that the installer of an update waits for the old app.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
const TRAY_ID: &str = "dandelion-tray";
const EVENT_DEEP_LINK: &str = "dandelion://deep-link";
const EVENT_STATE_UPDATED: &str = "dandelion://state-updated";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let installing = install::installer().is_some();
    let mut context = tauri::generate_context!();
    // The icon of the installer can be dragged while another app is in front, as in the Finder.
    context.config_mut().app.windows[0].accept_first_mouse = installing;
    let builder = tauri::Builder::default();
    // It has to be the first plugin. macOS already sends the links to the app that is open.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
        handle_cli_files(app, args.into_iter().skip(1));
        if let Err(error) = show_window(app) {
            app.state::<AppState>().report(error);
        }
    }));
    builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            if let Ok(log_dir) = app.path().app_log_dir() {
                if let Some(guard) = logging::init(&log_dir) {
                    app.manage(guard);
                }
            }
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
            app.manage::<Box<dyn LoginItem>>(Box::new(login::System));
            if let Err(error) = setup_tray(app.handle()) {
                tracing::warn!(%error, "could not set up system tray");
            }
            #[cfg(unix)]
            exit_when_terminated(app.handle())?;

            #[cfg(not(target_os = "macos"))]
            handle_cli_files(app.handle(), std::env::args().skip(1));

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
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" => {
                if let Some(state) = app.try_state::<AppState>() {
                    if state
                        .app_settings()
                        .is_ok_and(|settings| settings.minimize_to_tray)
                    {
                        api.prevent_close();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                let _ = show_window(app);
            }
            #[cfg(target_os = "macos")]
            RunEvent::Opened { urls } => {
                handle_opened_urls(app, urls);
            }
            RunEvent::Exit => {
                if let Some(state) = app.try_state::<AppState>() {
                    // The files of a torrent that is not saved in time are only checked again.
                    let _ = block_on(async { timeout(CLOSE_TIMEOUT, state.close()).await });
                }
            }
            _ => {}
        });
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Dandelion", true, None::<&str>)?;
    let pause_all = MenuItem::with_id(app, "pause_all", "Pause All", true, None::<&str>)?;
    let resume_all = MenuItem::with_id(app, "resume_all", "Resume All", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Dandelion", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&show, &sep1, &pause_all, &resume_all, &sep2, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Dandelion")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                let _ = show_window(app);
            }
            "pause_all" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app.try_state::<AppState>() {
                        if let Err(error) = state.pause_all(Slot::now()).await {
                            state.report(error);
                        } else {
                            let _ = app.emit(EVENT_STATE_UPDATED, ());
                        }
                    }
                });
            }
            "resume_all" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app.try_state::<AppState>() {
                        if let Err(error) = state.resume_all(Slot::now()).await {
                            state.report(error);
                        } else {
                            let _ = app.emit(EVENT_STATE_UPDATED, ());
                        }
                    }
                });
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = show_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Ends the app as the user does when another program asks for it, as the installer of an update.
#[cfg(unix)]
fn exit_when_terminated(app: &AppHandle) -> std::io::Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    // It only works inside the runtime.
    let mut terminated = block_on(async { signal(SignalKind::terminate()) })?;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        terminated.recv().await;
        app.exit(0);
    });
    Ok(())
}

#[cfg(target_os = "macos")]
fn handle_opened_urls(app: &AppHandle, urls: Vec<Url>) {
    let mut links = Vec::new();
    let mut files = Vec::new();
    for url in urls {
        if url.scheme() == "file" {
            if let Ok(path) = url.to_file_path() {
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
                {
                    if let Some(text) = path.to_str() {
                        files.push(text.to_owned());
                    }
                }
            }
        } else {
            links.push(url);
        }
    }
    if !links.is_empty() {
        open_links(app, links);
    }
    if !files.is_empty() {
        add_opened_files(app, files);
    }
}

#[cfg(not(target_os = "macos"))]
fn handle_cli_files(app: &AppHandle, args: impl Iterator<Item = String>) {
    let files: Vec<String> = args
        .filter(|arg| {
            std::path::Path::new(arg)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
        })
        .collect();
    if !files.is_empty() {
        add_opened_files(app, files);
    }
}

fn add_opened_files(app: &AppHandle, paths: Vec<String>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = app.try_state::<AppState>() {
            for path in paths {
                if let Err(error) = state.add(&path).await {
                    state.report(error);
                }
            }
            let _ = app.emit(EVENT_STATE_UPDATED, ());
            let _ = show_window(&app);
        }
    });
}

fn open_links(app: &AppHandle, links: Vec<Url>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    for link in links {
        let text: String = link.into();
        state.open_link(text);
    }
    let _ = app.emit(EVENT_DEEP_LINK, ());
    if let Err(error) = show_window(app) {
        state.report(error);
    }
}

fn show_window(app: &AppHandle) -> anyhow::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.show()?;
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

fn format_speed(bytes_per_sec: u64) -> String {
    const UNITS: [&str; 4] = ["B/s", "KiB/s", "MiB/s", "GiB/s"];
    let mut value = bytes_per_sec as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes_per_sec} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn tick(app: &AppHandle, awake: &mut Awake) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let tick = block_on(state.tick(Slot::now(), Instant::now()))?;
    if let Err(error) = awake.set(tick.keep_awake) {
        state.report(error);
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tooltip = if tick.active_count > 0 {
            format!(
                "Dandelion — ↓ {}  ↑ {}",
                format_speed(tick.total_download_speed),
                format_speed(tick.total_upload_speed)
            )
        } else {
            "Dandelion — Idle".to_owned()
        };
        let _ = tray.set_tooltip(Some(tooltip));
    }

    if let Some(window) = app.get_webview_window("main") {
        let bar = match tick.aggregate_progress {
            Some(progress) => ProgressBarState {
                status: Some(ProgressBarStatus::Normal),
                progress: Some((progress * 100.0).round() as u64),
            },
            None => ProgressBarState {
                status: Some(ProgressBarStatus::None),
                progress: None,
            },
        };
        let _ = window.set_progress_bar(bar);
        if window.is_visible().unwrap_or(false) {
            let _ = app.emit(EVENT_STATE_UPDATED, ());
        }
    }

    let settings = state.app_settings()?;
    if settings.notify_on_complete && !tick.newly_completed.is_empty() {
        let body = if tick.newly_completed.len() == 1 {
            format!("{} has finished downloading.", tick.newly_completed[0])
        } else {
            format!(
                "{} torrents have finished downloading.",
                tick.newly_completed.len()
            )
        };
        let _ = app
            .notification()
            .builder()
            .title("Download finished")
            .body(body)
            .show();
    }

    match tick.step {
        Step::Wait => {}
        Step::CountdownStarted => show_window(app)?,
        Step::Act => power::run(settings.after_downloads, app)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn sources(folder: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.extend(sources(&path));
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
        files
    }

    #[test]
    fn no_folder_uses_the_ones_above_it() {
        let rules: [(&str, &[&str]); 3] = [
            ("torrents", &["crate::commands"]),
            ("adapters", &["crate::commands", "crate::torrents"]),
            (
                "domain",
                &[
                    "crate::commands",
                    "crate::torrents",
                    "crate::adapters",
                    "librqbit::",
                    "tauri::",
                    "diesel::",
                ],
            ),
        ];
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        for (folder, forbidden) in rules {
            for file in sources(&src.join(folder)) {
                let text = fs::read_to_string(&file).unwrap();
                for (index, line) in text.lines().enumerate() {
                    for name in forbidden.iter().filter(|name| line.contains(**name)) {
                        found.push(format!("{}:{} uses {name}", file.display(), index + 1));
                    }
                }
            }
        }
        assert_eq!(found, Vec::<String>::new());
    }
}
