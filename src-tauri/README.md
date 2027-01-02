# The Dandelion backend

This folder is the Rust half of the app. It downloads the torrents with [librqbit](https://github.com/ikatson/rqbit), remembers them in SQLite, and opens the window with [Tauri](https://v2.tauri.app). The window shows the React app from [`src/`](../src/README.md), which calls the commands defined here.

## How it fits together

```
React UI ── invoke ──▶ commands.rs ──▶ AppState ──▶ librqbit Session   downloads
                                       (torrents/)
                                                ├──▶ adapters/          the database, the files and the system
                                                └──▶ domain/            the rules
```

| File                         | What it is for                                                                       |
| ---------------------------- | ------------------------------------------------------------------------------------ |
| `src/main.rs`                | Calls `run()` in `lib.rs`.                                                           |
| `src/lib.rs`                 | Starts Tauri, creates `AppState` and registers the commands.                         |
| `src/commands.rs`            | The commands the UI calls. Each one is thin and leaves the work to another module.   |
| `src/torrents/`              | `AppState` and everything done with a torrent. [Each thing has a file](#the-torrents-folder). |
| `src/domain/settings.rs`     | The settings of a torrent and the rules they must follow.                            |
| `src/domain/automation.rs`   | The preferences of the app, the weekly schedule, and when the downloads count as finished. |
| `src/domain/queue.rs`        | Decides which torrents download now and which ones wait.                             |
| `src/domain/file_kind.rs`    | Tells the type of a file from its extension.                                         |
| `src/adapters/db.rs`         | The SQLite store, with [Diesel](https://diesel.rs). The only file with queries.      |
| `src/adapters/schema.rs`     | The tables and columns, as Diesel sees them.                                         |
| `migrations/`                | The SQL that creates and changes the tables.                                         |
| `src/adapters/storage.rs`    | Tells librqbit where each file of a torrent is, and hides those that are not chosen. |
| `src/adapters/resume.rs`     | Tells whether the files of a torrent changed since its progress was saved.           |
| `src/adapters/relocation.rs` | Moves files to another folder, or copies them if it is in another disk.              |
| `src/adapters/discard.rs`    | Finds the downloaded files of a torrent and moves them to the Trash.                 |
| `src/adapters/power.rs`, `src/adapters/power/` | Quits the app, puts the computer to sleep or shuts it down, and keeps it awake while something downloads or is copied to another disk. There is one file for each system, and only the one for the current system is compiled. |
| `src/adapters/login.rs`      | Makes the system open the app when the user logs in.                                 |
| `src/adapters/install.rs`    | Copies the app to Applications when it runs from the macOS disk image.               |
| `tauri.conf.json`            | App name, window size, icons and build commands.                                     |
| `Info.plist`, `Entitlements.plist` | What macOS needs to let the app ask for permission to shut down.                     |
| `windows-app-manifest.xml`   | Tells Windows which version of its controls to use. `build.rs` adds it to the app and to the tests. |
| `capabilities/`              | What the UI may do with Tauri and its plugins, such as opening the file dialog.      |

### The layers

| Folder or file                  | What is in it                                                                | Which of the others it uses |
| ------------------------------- | ---------------------------------------------------------------------------- | --------------------------- |
| `src/lib.rs`, `src/commands.rs` | What Tauri starts and what the UI calls.                                     | All of them.                |
| `src/torrents/`                 | What the app does with its torrents: `AppState`, with a file for each thing. | `adapters` and `domain`.    |
| `src/adapters/`                 | What the app uses from outside: the database, the files and the system.      | `domain`.                   |
| `src/domain/`                   | The rules.                                                                   | None.                       |

Nothing uses what is above it in this table, and `domain` uses no files, network, database, librqbit or Tauri. A test in `lib.rs` looks in the text of each file for the names of the folders above it, and in `domain` also for librqbit, Tauri and Diesel. It does not see anything else, such as a file of `domain` that reads from the disk, so look at that when you review a change.

`AppState` uses librqbit and `Db` as they are. There is something to put in their place only where a test needs it: the `LoginItem` trait, and the functions that `AppState` keeps to delete, rename and copy files.

### The torrents folder

| File              | What it does                                                                               |
| ----------------- | ------------------------------------------------------------------------------------------ |
| `mod.rs`          | `AppState`, the types that several files use, and starting and closing the session.        |
| `adding.rs`       | Adds a `.torrent` file or a link.                                                          |
| `searching.rs`    | Looks for the files of a magnet link.                                                      |
| `loading.rs`      | Puts a torrent in the session, takes it out and saves its progress.                        |
| `asking.rs`       | Asks what to do with the files that are already there.                                     |
| `arranging.rs`    | Pauses and resumes, orders the list, and applies the schedule and the queue once a second. |
| `listing.rs`      | Joins the session and the database into what the UI shows.                                 |
| `options.rs`      | The settings of a torrent and which of its files are chosen.                               |
| `moving.rs`       | Moves the files of a torrent to another folder.                                            |
| `removing.rs`     | Removes a torrent, and its files if the user asks for it.                                  |
| `preferences.rs`  | The preferences of the app.                                                                |
| `files.rs`        | Where the files of a torrent are.                                                          |
| `test_support.rs` | A session with no network and the torrents that the tests of several files use.            |

Every file adds its methods to `AppState`. One that only its file uses is private, one that other files of the folder use is `pub(super)`, and one that `commands.rs` or `lib.rs` use is `pub`.

### Two sources of truth

- **The librqbit session** knows what is happening now: progress, speeds, peers and state. Dandelion deletes the folder it writes to, `session`, each time the app starts.
- **The database** knows what must survive a restart: the `.torrent` file, or the magnet link until there is one, the folder it downloads to, whether it is paused, its place in the list, its settings, and its [progress](#the-progress).

When the app starts, `AppState::new` reads the database and loads every torrent whose files are known into the session, which checks the files already on disk unless they are as they were when its progress was saved. A torrent that cannot be loaded stays in the list as an error, or as [asking](#files-that-are-already-there), and the others go on. If the reason is that its folder is not there, `follow_folder` loads it when the folder is back.

`list` joins both into `TorrentView`, which is what the UI receives once a second. A torrent is identified everywhere by its info hash.

### The download folder

`download_folder` in `AppSettings` is only for new torrents. It is `None` until the user answers the dialog that the UI shows the first time.

Each torrent keeps its own folder in the `folder` column, so changing the preference does not make the others download again. It is `NULL` in the torrents added before the folder could be chosen, which are in the Downloads folder of the system.

`move_files` moves the files of a torrent that is already in the list. The torrent is out of the session meanwhile. In the same disk, the files are only renamed. To another one, `Relocation` copies them, which can take long, so the torrent is listed as `moving` and the others go on. The old files are deleted only when every copy is on disk and the database has the new folder. It refuses to move a torrent that shares a file with another one, which would lose it. While files are being copied, no other torrent can be loaded or moved over them (`ensure_not_copying`). The files are compared with `canonicalize`, because two paths can lead to the same one.

### The progress

librqbit keeps which pieces a torrent has, in a file of its session folder, and believes it without looking at the files. Dandelion does not trust that file: it deletes the session folder each time it starts, and keeps the pieces in the `pieces` column with the size and modification time of each file in `file_stamps`. `load` gives the pieces to librqbit only if every file still has the same ones. Otherwise librqbit checks them all. Some disks store the dates less exactly, so `follow_copies` saves those of the copies after a move.

`save` stores the progress of a torrent when it is paused or finished, when it is loaded again with other settings or in another folder, and when the app ends (`close`, called from `lib.rs`). It also does it once when a torrent starts to download after its files were checked, to have something to compare them with later. What is saved of a torrent that is downloading does not match its files any more, so an app that is closed by force checks it again.

A download changes its files, so `save` only expects the ones that were already complete to be as they were the last time, and none to be shorter than what was downloaded of it. Otherwise another app changed one, so it saves the progress without stamps, and the files are checked when the torrent is loaded again.

The app waits three seconds for `close`, which saves every torrent before it waits for a copy to be undone.

### Files that are not chosen

A piece can have the end of a file that is chosen and the start of one that is not, and librqbit needs somewhere to write both. `Factory` in `storage.rs` gives it another place for the files that are not chosen: `.dandelion-<info hash>/<number>`, in the folder of the torrent. They go back to their place when they are chosen, and `update_settings` refuses it if another file is there. When a file is not chosen any more, it is hidden only if it is not complete, the `reused` column is false and the torrent shares no file with another one, because the files that the user already had, or that another torrent uses, must not disappear. That column is true for the torrents added before it existed.

Windows does not hide a folder because of its name, so `load` also sets its hidden attribute there.

If the disk is not connected when a torrent is removed, `remove` writes the hidden folder in the `leftovers` table. `tick` moves it to the Trash when the disk is back, and tries only once. `load` takes it off the table if the same torrent was added again and uses it.

### Magnet links

`add_link` only saves a magnet link, in the `link` column, so it answers at once. `follow_search` then looks for its files in the background, as long as it takes. When another peer sends their list, `store_found` puts the `.torrent` file in the place of the link, and the torrent is loaded like any other. `searches` has the searches that are running, which start again with the app.

### Files that are already there

librqbit overwrites the files it finds in the folder of a torrent, so `load` looks for them first. If there are any, it fails with `ExistingFiles`, and the torrent waits in the list, as `asking`, until the UI calls `reuse_files` or `change_folder`.

The `started` column tells the files of the user from those that Dandelion downloaded. It is set just before a torrent is added to the session for the first time, and from then on its files are not asked about. If librqbit cannot add the torrent, `load` sets it back and deletes the empty files that librqbit made before it failed. The `reused` column is set and restored in the same way.

### Installing on macOS

When the app runs from a mounted disk image, `lib.rs` does not create `AppState`, so no torrent starts, and the UI shows the installer. Commands that take `AppState` fail in that mode.

`install` copies the app to Applications and leaves the older one open, so a copy that fails interrupts nothing. `open_installed` quits the older one just before it opens the new one, because two copies would download the same torrents into the same files. Ending the process loses nothing: every change is already in the database, and the app saves the progress of the torrents when it is asked to end.

The copy in Applications has no quarantine mark, because the user already let macOS open the app. With the mark, macOS would block it again and run it from a temporary folder, and the installer would come back.

### The schedule, the queue and the end of the downloads

A thread started in `lib.rs` calls `AppState::tick` once a second. It does five things:

- **Follows the magnet links**, as explained [above](#magnet-links).
- **Applies the schedule and the queue.** `arrange` pauses or resumes each torrent in the session. The `paused` column is only what the user chose, so a torrent that is paused in the session and not in the database is waiting. The UI gets it as `scheduled` if the schedule does not let it run now, and as `queued` if it does.
- **Saves the [progress](#the-progress)** of the torrents that are paused or finished.
- **Notices that the downloads finished.** `Batch` remembers which torrents were unfinished. When none is left and at least one finished, it counts down a minute and then `power::run` does what the user chose.
- **Says whether to keep the computer awake**, which is while something is downloading or being copied to another disk. `lib.rs` passes the answer to `power::Awake`, always from the same thread, because Windows needs it.

librqbit has no queue or priorities. `Queue` gives the places there are, `max_downloads`, to the unfinished torrents that the user and the schedule allow, in the order of the `position` column. A download that receives nothing for a minute goes on, but leaves its place to the next one, so a torrent without peers at the top does not stop the others. Torrents that are seeding, being checked or paused by the user take no place.

Anything that adds, pauses, resumes, moves, reloads or removes a torrent holds the `changing` lock, so that `tick` never sees one halfway. `move_files` lets it go while it copies, and the torrent is in `unloaded` as `copying` meanwhile.

To try quitting, sleeping or shutting down, remember that `power::run` really does it. Tests must not call it.

### Opening at login

Only the system knows whether it opens the app at login, because the user can also change it there. So it is not in `AppSettings`: `open_at_login` asks the system each time the preferences open, and the UI only calls `set_open_at_login` if the user changed it. [auto-launch](https://github.com/zzzgydi/auto-launch) does it with a login item on macOS 13 or newer, a value in the `Run` key of the user on Windows, and a file in `~/.config/autostart` on Linux. On an older macOS it answers `null`, and the preferences do not show it.

`login::set` asks the system again after a change, because it can refuse it. macOS does that when the user turned the app off in its settings.

`login::System` really changes the system, and a development build registers itself in the place of the installed app. If you turn it on to try it, turn it off afterwards. Tests use `FakeItem` instead.

On Linux, auto-launch only looks at whether the file is there. It does not read what it opens or whether the desktop turned it off, and it ignores `XDG_CONFIG_HOME`.

## Adding a command

1. **Put the logic in a method of `AppState`**, in the file of `torrents/` that it belongs to, that returns `anyhow::Result`. Use `loaded_handle` to get a torrent:

   ```rust
   pub fn file_count(&self, info_hash: &str) -> anyhow::Result<usize> {
       self.loaded_handle(info_hash)?
           .with_metadata(|metadata| metadata.file_infos.len())
   }
   ```

2. **Add a thin command** in `commands.rs` that only calls it and turns the error into text for the UI:

   ```rust
   #[tauri::command]
   pub async fn torrent_file_count(
       info_hash: String,
       state: State<'_, AppState>,
   ) -> Result<usize, String> {
       state.file_count(&info_hash).map_err(to_message)
   }
   ```

3. **Register it** in `handler` in `commands.rs`. Without this it compiles, but the UI gets an error when it calls it.
4. **Add a typed function** in [`src/api.ts`](../src/api.ts). `info_hash` in Rust is `infoHash` in TypeScript.
5. **Add what it sends** to [`src/api.calls.json`](../src/api.calls.json), and the call to `src/api.test.ts`.

The app's own commands need no entry in `capabilities/`. A plugin function called from TypeScript does.

## Conventions

- **Errors:** return them with `?`, and add `.with_context(...)` saying what was being done. The user reads that text. Use `ensure!` and `bail!` for rules that are not met.
- **Data from the UI is not trusted.** Check it before saving it, as `TorrentSettings::validate` does.
- **Types sent to the UI** derive `Serialize` with `#[serde(rename_all = "camelCase")]`, and have a matching type in `api.ts`.
- **Only delete the user's files when they ask for it.** `remove_torrent` takes the answer from the UI as `delete_files`. Always pass `false` to `Session::delete`. They go to the Trash, and a file that cannot be moved there stays where it is. The folder of the files that are not chosen goes there even if `delete_files` is false or the torrent is not loaded, because the user cannot see it. If its disk is not connected, it goes when it is back. The only files deleted for good are the old ones of a move to another disk, once every copy is done and if none of them changed meanwhile.
- **A link opened from another app is not added by itself**, because any web page can open one. `open_link` keeps it until the UI asks for it with `take_link`, and the user decides.
- **Never open a downloaded file.** `reveal_torrent` only shows it in its folder, because a torrent can contain a program.

### Changing what is stored

- For a new setting of a torrent, add an `Option` field to `TorrentSettings`. Settings are stored as JSON, and rows saved before the field existed read as `None`.
- For a new preference of the whole app, add a field to `AppSettings`. It is stored as JSON too, and a missing field takes its default value.
- For anything else, write a migration. They are built into the app, and `Db::open` applies the missing ones in order.

To add a column, for example:

1. Create `migrations/<date>-<time>_<name>/up.sql`, such as `migrations/2027-01-15-000000_add_comment/up.sql`:

   ```sql
   ALTER TABLE torrents ADD COLUMN comment TEXT;
   ```

2. Add the column to `src/adapters/schema.rs`: `comment -> Nullable<Text>`.
3. Use it in `db.rs`. A query with a wrong column or type does not compile.

Never edit or delete a migration that has been released, because databases that already applied it will not run it again. Each one runs in a transaction, so one that fails leaves the database as it was, and the app does not start.

### librqbit details to know

- A magnet link only says which torrent it is, so librqbit asks other peers for the rest, and waits for them without a limit. It asks each peer only once, so `search` starts again every few minutes, to ask those that were busy. It asks with `list_only`, to get a `.torrent` file that can be saved and to touch no file.
- It downloads whatever an `http` address has into memory, whatever its size, so `add_link` downloads the file itself.
- It only takes the speed limits of a torrent when it is added, so changing them removes the torrent from the session and loads it again. The progress is saved first, so the files are not checked.
- A limit below 16 KiB/s makes every block fail.
- It asks for the storage of a torrent only when it is added, so changing the chosen files loads it again too.
- It only keeps the pieces of a torrent if it saves its session to disk, and then it refuses to add one that does not use its own storage, so `Factory` says that it is that one.
- When it is given the pieces of a torrent, it does not compare their hashes. It only notices a file that is missing or too short.
- It gives a torrent with several files a folder of its own only inside the default folder. With `output_folder` it uses that path as it is, so `own_folder` adds the folder.
- It refuses a `..` in the path of a file, but not one that starts with a byte order mark, which it drops later. `new_torrent` checks the paths as they will be used.
- When it deletes the files of a torrent, it also deletes the folder they were in if it is left empty, even if the user chose it. That is why `remove` deletes the files itself.
- It reports speeds in MiB/s, although the field is called `mbps`.

## Tests and checks

From this folder:

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets
```

Tests live at the end of each file. They use an in-memory database and, where a session is needed, one with no network (`offline_state` in `torrents/test_support.rs`, or `Show` for one that already has a torrent). Those for links talk only to servers they start on this computer. Keep it that way: `AppState::new` joins the DHT and asks the router to open a port.

The tests in `commands.rs` call the commands the way the UI does, in an app without a window ([`tauri::test`](https://docs.rs/tauri/latest/tauri/test/index.html)). [`src/api.calls.json`](../src/api.calls.json) has what `src/api.ts` sends with each command: `src/api.test.ts` checks that it sends exactly that, and the Rust tests that the commands accept it. They must not call `open_installed`, which quits the app in Applications and opens it again, or show a torrent in the file manager. `offline_state` deletes files instead of moving them to the Trash, so that the tests leave nothing in it. `install` is safe: it refuses to run outside a disk image.

## Dependencies

The Rust version is pinned in [`rust-toolchain.toml`](../rust-toolchain.toml), and rustup installs it for you. Make Cargo choose versions that work with it when you add or update a crate:

```sh
CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo add some-crate
```
