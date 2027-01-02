use std::path::PathBuf;
use std::time::Instant;

use anyhow::Context;
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::{Invoke, Response};
use tauri::{AppHandle, Runtime, State};
use tokio::task::block_in_place;

use crate::adapters::install::{self, Installer};
use crate::adapters::login::{self, LoginItem};
use crate::adapters::power;
use crate::domain::automation::{AppSettings, AutomationStatus, Slot};
use crate::domain::settings::TorrentSettings;
use crate::torrents::{to_message, AppState, TorrentDetails, TorrentOptions, TorrentView};

/// Every command the UI can call.
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        installer,
        applications_icon,
        install,
        open_installed,
        add_torrent,
        add_link,
        take_link,
        list_torrents,
        pause_torrent,
        resume_torrent,
        pause_all,
        resume_all,
        recheck_torrent,
        move_torrent,
        reuse_files,
        change_folder,
        move_files,
        remove_torrent,
        reveal_torrent,
        torrent_options,
        torrent_details,
        update_torrent_settings,
        app_settings,
        update_app_settings,
        set_download_folder,
        open_at_login,
        set_open_at_login,
        automation_status,
        cancel_after_downloads
    ]
}

#[tauri::command]
pub async fn installer() -> Option<Installer> {
    install::installer()
}

#[tauri::command]
pub async fn applications_icon() -> Result<Response, String> {
    spawn_blocking(install::applications_icon)
        .await
        .map_err(|error| error.to_string())?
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
pub async fn open_installed<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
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
pub async fn take_link(state: State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(state.take_link())
}

#[tauri::command]
pub async fn list_torrents(state: State<'_, AppState>) -> Result<Vec<TorrentView>, String> {
    block_in_place(|| state.list(Slot::now())).map_err(to_message)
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
pub async fn pause_all(state: State<'_, AppState>) -> Result<(), String> {
    state.pause_all(Slot::now()).await.map_err(to_message)
}

#[tauri::command]
pub async fn resume_all(state: State<'_, AppState>) -> Result<(), String> {
    state.resume_all(Slot::now()).await.map_err(to_message)
}

#[tauri::command]
pub async fn recheck_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state.recheck(&info_hash).await.map_err(to_message)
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
pub async fn reuse_files(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state.reuse_files(&info_hash).await.map_err(to_message)
}

#[tauri::command]
pub async fn change_folder(
    info_hash: String,
    folder: PathBuf,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .change_folder(&info_hash, &folder)
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn move_files(
    info_hash: String,
    folder: PathBuf,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .move_files(&info_hash, &folder)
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
    let path = block_in_place(|| state.first_entry(&info_hash)).map_err(to_message)?;
    // Opening the path instead would run a torrent that is named like an app bundle.
    spawn_blocking(move || {
        tauri_plugin_opener::reveal_item_in_dir(&path)
            .with_context(|| format!("showing {}", path.display()))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(to_message)
}

#[tauri::command]
pub async fn torrent_options(
    info_hash: String,
    state: State<'_, AppState>,
) -> Result<TorrentOptions, String> {
    block_in_place(|| state.options(&info_hash)).map_err(to_message)
}

#[tauri::command]
pub async fn torrent_details(
    info_hash: String,
    state: State<'_, AppState>,
) -> Result<TorrentDetails, String> {
    block_in_place(|| state.details(&info_hash)).map_err(to_message)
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
    block_in_place(|| state.app_settings()).map_err(to_message)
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
        .and_then(|()| block_in_place(|| state.set_app_settings(&settings)))
        .map_err(to_message)
}

#[tauri::command]
pub async fn set_download_folder(
    folder: PathBuf,
    state: State<'_, AppState>,
) -> Result<(), String> {
    block_in_place(|| state.set_download_folder(folder)).map_err(to_message)
}

#[tauri::command]
pub async fn open_at_login(
    login_item: State<'_, Box<dyn LoginItem>>,
) -> Result<Option<bool>, String> {
    block_in_place(|| login_item.is_enabled()).map_err(to_message)
}

#[tauri::command]
pub async fn set_open_at_login(
    enabled: bool,
    login_item: State<'_, Box<dyn LoginItem>>,
) -> Result<(), String> {
    block_in_place(|| login::set(&**login_item, enabled)).map_err(to_message)
}

#[tauri::command]
pub async fn automation_status(state: State<'_, AppState>) -> Result<AutomationStatus, String> {
    block_in_place(|| state.automation_status(Instant::now())).map_err(to_message)
}

#[tauri::command]
pub async fn cancel_after_downloads(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_countdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{json, Map, Value};
    use tauri::async_runtime::block_on;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
    use tauri::test::{
        get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
    };
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewWindow, WebviewWindowBuilder};
    use ts_rs::TS;

    use super::*;
    use crate::adapters::login::tests::{Answer, FakeItem};
    use crate::domain::automation::{AfterDownloads, SlotMode};
    use crate::domain::file_kind::FileKind;
    use crate::torrents::test_support::{offline_state, Show};
    use crate::torrents::{PeerInfo, TorrentFile, TorrentState};

    /// What `src/api.ts` sends with each command. `src/api.test.ts` checks that it does.
    fn calls_of_the_ui() -> Map<String, Value> {
        serde_json::from_str(include_str!("../../src/api.calls.json")).unwrap()
    }

    struct Ui(WebviewWindow<MockRuntime>);

    impl Ui {
        fn new(state: AppState) -> Self {
            Self::with_login_item(state, FakeItem::new(Some(false), Answer::Allow))
        }

        fn with_login_item(state: AppState, login_item: FakeItem) -> Self {
            let app = mock_builder()
                .manage(state)
                .manage::<Box<dyn LoginItem>>(Box::new(login_item))
                .invoke_handler(handler())
                .build(mock_context(noop_assets()))
                .unwrap();
            let window = WebviewWindowBuilder::new(&app, "main", Default::default());
            Self(window.build().unwrap())
        }

        /// Takes over the torrents of `show`, which is left with an empty list.
        fn of(show: &mut Show) -> Self {
            let empty = block_on(offline_state(&show.dir));
            Self::new(std::mem::replace(&mut show.state, empty))
        }

        fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
            self.respond(command, args)
                .map(|body| body.deserialize().unwrap())
        }

        fn respond(&self, command: &str, args: Value) -> Result<InvokeResponseBody, Value> {
            let url = if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            };
            let request = InvokeRequest {
                cmd: command.to_owned(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: url.parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_owned(),
            };
            get_ipc_response(&self.0, request)
        }

        fn list(&self) -> Vec<Value> {
            let torrents = self.call("list_torrents", json!({})).unwrap();
            torrents.as_array().unwrap().clone()
        }

        fn list_once_checked(&self) -> Vec<Value> {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let torrents = self.list();
                if torrents
                    .iter()
                    .all(|torrent| torrent["state"] != "checking")
                {
                    return torrents;
                }
                assert!(Instant::now() < deadline, "still checking: {torrents:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn generates_matching_typescript_definitions() {
        let cfg = ts_rs::Config::default();
        let generated = [
            "// Auto-verified by `cargo test` via ts-rs. Do not diverge from Rust IPC types.",
            &format!("export {}", TorrentState::decl(&cfg)),
            &format!("export {}", FileKind::decl(&cfg)),
            &format!("export {}", TorrentView::decl(&cfg)),
            &format!("export {}", TorrentSettings::decl(&cfg)),
            &format!("export {}", TorrentFile::decl(&cfg)),
            &format!("export {}", TorrentOptions::decl(&cfg)),
            &format!("export {}", PeerInfo::decl(&cfg)),
            &format!("export {}", TorrentDetails::decl(&cfg)),
            &format!("export {}", AfterDownloads::decl(&cfg)),
            &format!("export {}", SlotMode::decl(&cfg)),
            &format!("export {}", AppSettings::decl(&cfg)),
            &format!("export {}", AutomationStatus::decl(&cfg)),
            &format!("export {}", Installer::decl(&cfg)),
        ]
        .join("\n\n")
            + "\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/api.generated.ts");
        if std::env::var("UPDATE_TS_TYPES").is_ok() {
            std::fs::write(&path, &generated).unwrap();
        }
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            existing, generated,
            "src/api.generated.ts is out of date; run UPDATE_TS_TYPES=1 cargo test generates_matching_typescript_definitions"
        );
    }

    #[test]
    fn accepts_every_call_of_the_ui() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));
        let mut calls = calls_of_the_ui();
        // It quits the app in Applications and opens it again.
        calls.remove("open_installed").unwrap();
        // Two calls at once share a temporary file, and another test makes this one.
        calls.remove("applications_icon").unwrap();

        for (command, args) in calls {
            if let Err(error) = ui.call(&command, args) {
                let text = error.as_str().unwrap();
                assert!(!text.starts_with("invalid args"), "{text}");
                assert_ne!(text, format!("Command {command} not found"));
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sends_the_applications_icon_of_the_system_as_bytes() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));

        let Ok(InvokeResponseBody::Raw(icon)) = ui.respond("applications_icon", json!({})) else {
            panic!("the icon was not sent as bytes");
        };

        assert!(icon.starts_with(b"\x89PNG"));
    }

    #[test]
    fn adds_a_torrent_and_lists_it() {
        let show = block_on(Show::new("command-add"));
        let ui = Ui::new(block_on(offline_state(&show.dir)));
        assert!(ui.list().is_empty());

        let added = ui.call("add_torrent", json!({ "path": show.torrent_path }));

        assert_eq!(added, Ok(Value::Null));
        assert_eq!(ui.list()[0]["state"], "asking");
        let reused = ui.call("reuse_files", json!({ "infoHash": show.info_hash }));
        assert_eq!(reused, Ok(Value::Null));
        assert_eq!(
            ui.list_once_checked(),
            [json!({
                "infoHash": show.info_hash,
                "name": "show",
                "kind": "folder",
                "state": "seeding",
                "totalBytes": 49152,
                "progressBytes": 49152,
                "uploadedBytes": 0,
                "ratio": 0.0,
                "downloadSpeed": 0,
                "uploadSpeed": 0,
                "peers": 0,
                "eta": null,
                "error": null,
            })]
        );
    }

    #[test]
    fn downloads_to_another_folder_when_the_files_are_already_there() {
        let show = block_on(Show::new("command-folder"));
        let ui = Ui::new(block_on(offline_state(&show.dir)));
        let folder = show.dir.join("another");
        std::fs::create_dir(&folder).unwrap();
        ui.call("add_torrent", json!({ "path": show.torrent_path }))
            .unwrap();

        let args = json!({ "infoHash": show.info_hash, "folder": folder });
        assert_eq!(ui.call("change_folder", args), Ok(Value::Null));

        assert_eq!(ui.list_once_checked()[0]["state"], "downloading");
        assert!(folder.join("show/1.mkv").exists());
    }

    #[test]
    fn hands_over_queued_links_in_order() {
        let state = block_on(offline_state(&std::env::temp_dir()));
        state.open_link("magnet:?xt=first".to_owned());
        state.open_link("magnet:?xt=last".to_owned());
        let ui = Ui::new(state);

        let take = || ui.call("take_link", json!({})).unwrap();

        assert_eq!(take(), "magnet:?xt=first");
        assert_eq!(take(), "magnet:?xt=last");
        assert_eq!(take(), Value::Null);
        assert!(ui.list().is_empty());
    }

    #[test]
    fn pauses_and_resumes_a_torrent() {
        let mut show = block_on(Show::new("command-pause"));
        let ui = Ui::of(&mut show);
        let args = json!({ "infoHash": show.info_hash });

        ui.call("pause_torrent", args.clone()).unwrap();
        assert_eq!(ui.list()[0]["state"], "paused");

        ui.call("resume_torrent", args).unwrap();
        assert_eq!(ui.list()[0]["state"], "seeding");
    }

    #[test]
    fn pauses_and_resumes_all_torrents() {
        let mut show = block_on(Show::new("command-pause-all"));
        let ui = Ui::of(&mut show);

        ui.call("pause_all", json!({})).unwrap();
        assert_eq!(ui.list()[0]["state"], "paused");

        ui.call("resume_all", json!({})).unwrap();
        assert_eq!(ui.list()[0]["state"], "seeding");
    }

    #[test]
    fn returns_details_and_rechecks_a_torrent() {
        let mut show = block_on(Show::new("command-details"));
        let ui = Ui::of(&mut show);
        let args = json!({ "infoHash": show.info_hash });

        let details = ui.call("torrent_details", args.clone()).unwrap();
        assert_eq!(details["infoHash"], show.info_hash);
        assert_eq!(details["name"], "show");
        assert!(details["magnetUri"]
            .as_str()
            .unwrap()
            .starts_with(&format!("magnet:?xt=urn:btih:{}", show.info_hash)));
        assert_eq!(details["files"].as_array().unwrap().len(), 2);

        assert_eq!(ui.call("recheck_torrent", args), Ok(Value::Null));
        assert_eq!(ui.list_once_checked()[0]["state"], "seeding");
    }

    #[test]
    fn moves_a_torrent() {
        let mut show = block_on(Show::new("command-move"));
        let movie = block_on(show.add_unfinished("movie.mkv", 3));
        let ui = Ui::of(&mut show);
        let order = || -> Vec<Value> {
            let torrents = ui.list();
            torrents.iter().map(|t| t["infoHash"].clone()).collect()
        };
        assert_eq!(order(), [json!(show.info_hash), json!(movie)]);

        ui.call("move_torrent", json!({ "infoHash": movie, "index": 0 }))
            .unwrap();

        assert_eq!(order(), [json!(movie), json!(show.info_hash)]);
    }

    #[test]
    fn removes_a_torrent_and_deletes_its_files_only_when_asked() {
        for delete_files in [false, true] {
            let mut show = block_on(Show::new(&format!("command-remove-{delete_files}")));
            let ui = Ui::of(&mut show);

            ui.call(
                "remove_torrent",
                json!({ "infoHash": show.info_hash, "deleteFiles": delete_files }),
            )
            .unwrap();

            assert!(ui.list().is_empty());
            assert_eq!(show.dir.join("show/1.mkv").exists(), !delete_files);
        }
    }

    #[test]
    fn saves_the_settings_of_a_torrent() {
        let mut show = block_on(Show::new("command-settings"));
        let ui = Ui::of(&mut show);
        let args = json!({ "infoHash": show.info_hash });

        let mut options = ui.call("torrent_options", args.clone()).unwrap();
        assert_eq!(
            options["settings"],
            json!({ "downloadLimit": null, "uploadLimit": null, "onlyFiles": null })
        );
        let files = options["files"].as_array_mut().unwrap();
        let ids: Vec<_> = files.iter().map(|file| file["id"].clone()).collect();
        assert_eq!(ids, [0, 1]);
        files.sort_by_key(|file| file["bytes"].as_u64());
        assert_eq!(files[0]["path"], "1.mkv");
        assert_eq!(files[1]["bytes"], 32768);

        let mut update = calls_of_the_ui()["update_torrent_settings"].clone();
        update["infoHash"] = json!(show.info_hash);
        ui.call("update_torrent_settings", update.clone()).unwrap();

        let options = ui.call("torrent_options", args).unwrap();
        assert_eq!(options["settings"], update["settings"]);
    }

    #[test]
    fn saves_the_preferences() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));
        let defaults = json!({
            "afterDownloads": "nothing",
            "scheduleEnabled": false,
            "schedule": vec![["active"; 24]; 7],
            "maxDownloads": 3,
            "downloadFolder": null,
            "globalDownloadLimit": null,
            "globalUploadLimit": null,
            "altDownloadLimit": null,
            "altUploadLimit": null,
            "maxSeedRatio": null,
            "maxSeedMinutes": null,
            "minimizeToTray": false,
            "notifyOnComplete": true,
            "listenPort": null,
            "enableUpnp": true,
            "enableDht": true,
            "bindInterface": null,
        });
        assert_eq!(ui.call("app_settings", json!({})), Ok(defaults));

        let mut update = calls_of_the_ui()["update_app_settings"].clone();
        update["settings"]["downloadFolder"] = json!(std::env::temp_dir());
        ui.call("update_app_settings", update.clone()).unwrap();

        let saved = ui.call("app_settings", json!({})).unwrap();
        assert_eq!(saved, update["settings"]);
    }

    #[test]
    fn saves_the_download_folder_without_changing_the_other_preferences() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));
        let mut expected = ui.call("app_settings", json!({})).unwrap();
        expected["downloadFolder"] = json!(std::env::temp_dir());

        let args = json!({ "folder": std::env::temp_dir() });
        ui.call("set_download_folder", args).unwrap();

        assert_eq!(ui.call("app_settings", json!({})), Ok(expected));
    }

    #[test]
    fn opens_at_login_while_it_is_turned_on() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));
        let opens_at_login = || ui.call("open_at_login", json!({}));
        assert_eq!(opens_at_login(), Ok(json!(false)));

        for enabled in [true, false] {
            let args = json!({ "enabled": enabled });
            assert_eq!(ui.call("set_open_at_login", args), Ok(Value::Null));
            assert_eq!(opens_at_login(), Ok(json!(enabled)));
        }
    }

    #[test]
    fn reports_that_the_system_refuses_to_open_it_at_login() {
        let ui = Ui::with_login_item(
            block_on(offline_state(&std::env::temp_dir())),
            FakeItem::new(Some(false), Answer::Fail),
        );

        let error = ui.call("set_open_at_login", json!({ "enabled": true }));

        let text = error.unwrap_err();
        let text = text.as_str().unwrap();
        assert!(text.contains("settings of the system"), "{text}");
        assert!(text.contains("status: 11"), "{text}");
        assert_eq!(ui.call("open_at_login", json!({})), Ok(json!(false)));
    }

    #[test]
    fn tells_the_ui_when_the_system_cannot_open_it_at_login() {
        let ui = Ui::with_login_item(
            block_on(offline_state(&std::env::temp_dir())),
            FakeItem::new(None, Answer::Fail),
        );

        assert_eq!(ui.call("open_at_login", json!({})), Ok(Value::Null));
    }

    #[test]
    fn reports_that_there_is_no_countdown() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));

        let cancelled = ui.call("cancel_after_downloads", json!({}));

        assert_eq!(cancelled, Ok(Value::Null));
        assert_eq!(
            ui.call("automation_status", json!({})),
            Ok(json!({ "afterDownloads": "nothing", "secondsLeft": null, "failure": null }))
        );
    }

    #[test]
    fn reports_errors_as_text() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));
        let unknown = "a".repeat(40);
        let cases = [
            (
                "add_torrent",
                json!({ "path": "missing.torrent" }),
                "missing.torrent",
            ),
            (
                "add_link",
                json!({ "link": "ftp://example.com/a.torrent" }),
                "unsupported URL",
            ),
            (
                "reveal_torrent",
                json!({ "infoHash": unknown }),
                "is not loaded",
            ),
            ("pause_torrent", json!({}), "infoHash"),
            (
                "set_download_folder",
                json!({ "folder": "missing" }),
                "is not there",
            ),
            ("install", json!({}), "already installed"),
        ];

        for (command, args, expected) in cases {
            let error = ui.call(command, args).unwrap_err();
            let text = error.as_str().unwrap();
            assert!(text.contains(expected), "{command}: {text}");
        }
    }

    #[test]
    fn has_no_installer_outside_a_disk_image() {
        let ui = Ui::new(block_on(offline_state(&std::env::temp_dir())));

        assert_eq!(ui.call("installer", json!({})), Ok(Value::Null));
    }
}
