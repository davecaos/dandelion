mod adapters;
mod commands;
mod domain;
mod torrents;

use std::time::{Duration, Instant};

use tauri::async_runtime::{block_on, spawn_blocking};
use tauri::{AppHandle, Manager, RunEvent, Url};
use tauri_plugin_deep_link::DeepLinkExt;
use tokio::time::timeout;

use adapters::install;
use adapters::login::{self, LoginItem};
use adapters::power::{self, Awake};
use domain::automation::{Slot, Step};
use torrents::AppState;

/// Shorter than the time that the installer of an update waits for the old app.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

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
            app.manage::<Box<dyn LoginItem>>(Box::new(login::System));
            #[cfg(unix)]
            exit_when_terminated(app.handle())?;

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
        .run(|app, event| {
            if let (RunEvent::Exit, Some(state)) = (event, app.try_state::<AppState>()) {
                // The files of a torrent that is not saved in time are only checked again.
                let _ = block_on(async { timeout(CLOSE_TIMEOUT, state.close()).await });
            }
        });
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
