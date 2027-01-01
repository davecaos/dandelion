<p align="center">
  <img src="docs/dandelion-animated.svg" width="240" alt="Dandelion logo: a dandelion losing its seeds in the wind">
</p>

<h1 align="center">Dandelion</h1>

<p align="center">
  <a href="https://v2.tauri.app"><img src="https://img.shields.io/badge/Made%20with-Tauri%202-24C8D8?logo=tauri&logoColor=white" alt="Made with Tauri 2"></a>
</p>

A small desktop BitTorrent client built with Tauri 2, Rust, React and TypeScript. It is a prototype: you add `.torrent` files or links, they download side by side, and the list is still there the next time you open the app.

<p align="center">
  <img src="docs/screenshot.png" width="800" alt="Dandelion in light mode, downloading a folder, a movie, an album and other torrents at the same time">
</p>

## Install

On macOS, with Apple silicon or Intel:

1. Download the `.dmg` from the [latest release](https://github.com/davecaos/dandelion/releases/latest).
2. Open it and drag Dandelion to Applications.
3. Open Dandelion. macOS blocks it the first time, because the app is not notarized by Apple.
4. Go to System Settings > Privacy & Security, find the message about Dandelion and choose Open Anyway.

There are no installers for Windows or Linux yet, but you can [build the app](#build) yourself.

## Features

- Add one or more `.torrent` files from a file dialog.
- Choose where torrents are downloaded. Dandelion asks the first time it opens, suggests the Downloads folder of the system, and lets you change it in the preferences.
- Paste a magnet link, an info hash or the address of a `.torrent` file at the top of the window, and press Enter or the + button. If the link asks for only some of the files, only those are downloaded.
- A magnet link goes to the list at once. Dandelion looks for its files until another peer sends their list, and goes on looking after a restart.
- If files of a new torrent are already in the download folder, Dandelion asks before touching them. You can reuse them, choose another folder, remove the torrent or decide later.
- Click a magnet link in the browser to open Dandelion with the link ready to add.
- A download queue: the torrents at the top of the list go first, three at a time, and the others wait. You can change that number or remove the limit in the preferences. A download that receives nothing for a minute stops counting, so it does not hold back the next one.
- Drag a torrent up or down to change its priority, or press Alt with the up or down arrow.
- A live list with progress, state (searching, waiting for your answer, checking files, downloading, seeding, waiting for schedule, queued, paused or error), size, download and upload speed, connected peers and time left.
- An icon on each torrent for the type of file it is: folder, video, audio, image, document, archive or disk image.
- Click a torrent to show its files in the folder they download to. A torrent that is waiting for your answer asks again instead.
- Pause, resume and remove a torrent. Removing asks whether to move the downloaded files to the Trash too.
- Settings for each torrent: a download limit, an upload limit and which files to download.
- A weekly schedule for all torrents: for each hour, download and seed, only download, only seed, or neither. Turning it off keeps the hours you chose.
- When the downloads finish, Dandelion can quit, put the computer to sleep or shut it down. It gives you a minute to cancel.
- The computer does not go to sleep on its own while something is downloading. The screen can still turn off.
- The list is saved in a local SQLite database and restored when the app starts. Paused torrents stay paused.

## Stack

| Part              | Version                                                                        |
| ----------------- | ------------------------------------------------------------------------------ |
| Tauri             | 2.13.1                                                                         |
| Rust              | 1.94.1, pinned in `rust-toolchain.toml`                                        |
| TypeScript        | 5.9                                                                            |
| React             | 19                                                                             |
| Vite              | 7                                                                              |
| Tailwind CSS      | 4                                                                              |
| BitTorrent engine | [librqbit](https://github.com/ikatson/rqbit) 9.1.0                             |
| SQLite            | [Diesel](https://diesel.rs) 2.4 with the bundled SQLite                        |

## Requirements

- Node.js 20 (20.19 or newer) or Node.js 22.12 or newer, and npm.
- [rustup](https://rustup.rs). It picks up the Rust version pinned in `rust-toolchain.toml`.
- The [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

## Development

```sh
npm install
npm run tauri dev
```

## Tests

```sh
npm test                        # UI unit tests, with Vitest
npx playwright install webkit   # once, before the first npm run test:e2e
npm run test:e2e                # the whole UI in WebKit, with Playwright
cd src-tauri && cargo test      # Rust tests, and the commands the UI calls
```

The UI tests need Node.js 22.22.2 or newer 22.x, or 24.15 or newer. The Playwright tests replace the Rust side with a fake one, so they download nothing.

GitHub Actions runs all of them when a release is published, and builds the app on macOS, Windows and Linux. It does not run on pull requests or on pushes to `main`, so run them yourself before you merge.

## Build

```sh
npm run tauri build
```

The bundles are written to `src-tauri/target/release/bundle/`.

To build one macOS installer for both Apple silicon and Intel:

```sh
rustup target add x86_64-apple-darwin   # once
npm run tauri build -- --target universal-apple-darwin
```

It is written to `src-tauri/target/universal-apple-darwin/release/bundle/dmg/`.

The macOS app is signed ad hoc, without an Apple Developer ID, and is not notarized, so people have to allow it the first time, as explained in [Install](#install).

## Where things are stored

- The torrent list is `torrents.db` in the app data directory. On macOS that is `~/Library/Application Support/com.dandelion.desktop/torrents.db`.
- Downloaded files go to the folder you chose. A torrent with several files gets its own folder inside it.

The database keeps a copy of each `.torrent` file, so the original can be moved or deleted after adding it. For a magnet link, it keeps the one received from other peers.

## Code layout

- `src-tauri/`: the Rust backend. [Its README](src-tauri/README.md) explains how it is built and how to add commands.
- `src-tauri/src/commands.rs`: the Tauri commands the UI calls.
- `src-tauri/src/db.rs`: the SQLite store.
- `src-tauri/migrations/`: the changes to the database, applied when the app starts.
- `src-tauri/src/file_kind.rs`: the type of a file, from its extension.
- `src-tauri/src/settings.rs`: the settings of a torrent and their limits.
- `src-tauri/src/automation.rs`: the weekly schedule, and when the downloads count as finished.
- `src-tauri/src/queue.rs`: which torrents download now and which ones wait.
- `src-tauri/src/power.rs`: quitting, sleeping and shutting down.
- `src-tauri/src/install.rs`: copying the app to Applications from the macOS disk image.
- `src-tauri/src/torrents.rs`: the librqbit session and everything done with a torrent.
- `src/`: the React UI. It asks for the list once a second. [Its README](src/README.md) explains how it is built and how to add components.
- `src/components/`: the generic components, which know nothing about torrents.
- `src/ui/`: the parts of this app, built from those components.
- `e2e/`: the Playwright tests.

## Limitations

- Looking for the files of a magnet link does not count as a download. It ignores the schedule, does not keep the computer awake, and does not hold back what Dandelion does when the downloads finish.
- Magnet links that are only for BitTorrent v2 do not work.
- If another app already opens magnet links, the system or the browser decides which one to use. On Linux, clicking a link only works if Dandelion was installed from a package, not with the AppImage.
- Changing the download folder is only for new torrents. Those already in the list stay in the folder they were added to, and cannot be moved from Dandelion.
- If the disk of a torrent is not connected, the torrent shows an error and goes on when you connect it. This only works with folders chosen in Dandelion, and not if the system leaves an empty folder in the place of the disk, as some Linux setups do.
- If you reuse files that were already there, the parts that do not match the torrent are overwritten, and they do not go to the Trash.
- Files are checked again every time the app starts, which takes a while for large torrents.
- Files that cannot be moved to the Trash, such as those on some network disks, stay where they are, and Dandelion tells you. On macOS, the Trash may not offer Put Back for them.
- Changing the speed limit of a torrent checks its files again before it goes on.
- The order of the list decides which torrents download, not how the speed is shared among the ones that are downloading.
- Files that are not chosen still appear in the folder, empty or partly downloaded.
- The app listens for peers on the first free TCP port from 4240 to 4259 and asks the router to forward it over UPnP.
- The schedule does not open Dandelion or wake the computer. If you put the computer to sleep or close the lid of a laptop, the downloads stop.
- The action for when the downloads finish needs at least one to finish while the app is open. It does not wait for seeding, or for torrents that are paused or have an error, but it does wait for those the schedule or the queue is holding back.
- On macOS, shutting down needs permission to control System Events. macOS asks for it when you choose that option, and may ask again after an update, because the app is not signed with an Apple Developer ID.
- A shutdown is a normal one, so another app with unsaved changes can stop it.
- On Windows, sleeping does not work on computers with Modern Standby, which includes many recent laptops. Dandelion tells you when you save that option.
- On Linux, sleeping and shutting down need systemd, and a user who can do it without a password. Dandelion tells you when you save that option.
- Nobody has tried it on Windows or Linux yet: there, only the build and the automatic tests are checked.
