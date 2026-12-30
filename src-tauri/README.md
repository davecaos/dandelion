# The Dandelion backend

This folder is the Rust half of the app. It downloads the torrents with [librqbit](https://github.com/ikatson/rqbit), remembers them in SQLite, and opens the window with [Tauri](https://v2.tauri.app). The window shows the React app from [`src/`](../src/README.md), which calls the commands defined here.

## How it fits together

```
React UI ── invoke ──▶ commands.rs ──▶ AppState ──▶ librqbit Session   downloads
                                       (torrents.rs)
                                                └──▶ Db (db.rs)         what to remember
```

| File                | What it is for                                                                       |
| ------------------- | ------------------------------------------------------------------------------------ |
| `src/main.rs`       | Calls `run()` in `lib.rs`.                                                           |
| `src/lib.rs`        | Starts Tauri, creates `AppState` and registers the commands.                         |
| `src/commands.rs`   | The commands the UI calls. Each one only calls `AppState`.                           |
| `src/torrents.rs`   | `AppState` and everything done with a torrent.                                       |
| `src/db.rs`         | The SQLite store, with [Diesel](https://diesel.rs). The only file with queries.      |
| `src/schema.rs`     | The tables and columns, as Diesel sees them.                                         |
| `migrations/`       | The SQL that creates and changes the tables.                                         |
| `src/settings.rs`   | The settings of a torrent and the rules they must follow.                            |
| `src/file_kind.rs`  | Tells the type of a file from its extension.                                         |
| `tauri.conf.json`   | App name, window size, icons and build commands.                                     |
| `capabilities/`     | What the UI may do with Tauri and its plugins, such as opening the file dialog.      |

### Two sources of truth

- **The librqbit session** knows what is happening now: progress, speeds, peers and state. It lives in memory only.
- **The database** knows what must survive a restart: the `.torrent` file, whether it is paused, and its settings.

When the app starts, `AppState::new` reads the database and loads every torrent into the session, which checks the files already on disk. A torrent that cannot be loaded stays in the list as an error, and the others go on.

`list` joins both into `TorrentView`, which is what the UI receives once a second. A torrent is identified everywhere by its info hash.

## Adding a command

1. **Put the logic in a method of `AppState`**, in `torrents.rs`, that returns `anyhow::Result`. Use `loaded_handle` to get a torrent:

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

3. **Register it** in `generate_handler!` in `lib.rs`. Without this it compiles, but the UI gets an error when it calls it.
4. **Add a typed function** in [`src/api.ts`](../src/api.ts). `info_hash` in Rust is `infoHash` in TypeScript.

The app's own commands need no entry in `capabilities/`. A plugin function called from TypeScript does.

## Conventions

- **Errors:** return them with `?`, and add `.with_context(...)` saying what was being done. The user reads that text. Use `ensure!` and `bail!` for rules that are not met.
- **Data from the UI is not trusted.** Check it before saving it, as `TorrentSettings::validate` does.
- **Types sent to the UI** derive `Serialize` with `#[serde(rename_all = "camelCase")]`, and have a matching type in `api.ts`.
- **Only delete the user's files when they ask for it.** `remove_torrent` takes the answer from the UI as `delete_files`. Anything else that takes a torrent out of the session passes `false`.
- **Never open a downloaded file.** `reveal_torrent` only shows it in its folder, because a torrent can contain a program.

### Changing what is stored

- For a new setting of a torrent, add an `Option` field to `TorrentSettings`. Settings are stored as JSON, and rows saved before the field existed read as `None`.
- For anything else, write a migration. They are built into the app, and `Db::open` applies the missing ones in order.

To add a column, for example:

1. Create `migrations/<date>-<time>_<name>/up.sql`, such as `migrations/2027-01-15-000000_add_folder/up.sql`:

   ```sql
   ALTER TABLE torrents ADD COLUMN folder TEXT;
   ```

2. Add the column to `src/schema.rs`: `folder -> Nullable<Text>`.
3. Use it in `db.rs`. A query with a wrong column or type does not compile.

Never edit or delete a migration that has been released, because databases that already applied it will not run it again. Each one runs in a transaction, so one that fails leaves the database as it was, and the app does not start.

### librqbit details to know

- It only takes the speed limits of a torrent when it is added, so changing them removes the torrent from the session and loads it again.
- A limit below 16 KiB/s makes every block fail.
- The chosen files cannot be changed while a torrent is being checked, so in that state it is loaded again too.
- It reports speeds in MiB/s, although the field is called `mbps`.

## Tests and checks

From this folder:

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets
```

Tests live at the end of each file. They use an in-memory database and, where a session is needed, one with no network (`offline_state` in `torrents.rs`, or `Show` for one that already has a torrent). Keep it that way: `AppState::new` joins the DHT and asks the router to open a port.

## Dependencies

The Rust version is pinned in [`rust-toolchain.toml`](../rust-toolchain.toml), and rustup installs it for you. Make Cargo choose versions that work with it when you add or update a crate:

```sh
CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo add some-crate
```
