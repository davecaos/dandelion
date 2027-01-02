import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  AutomationStatus,
  InstallerInfo,
  Torrent,
  TorrentDetails,
  TorrentOptions,
  TorrentSettings,
} from "./api.generated";

export type {
  AfterDownloads,
  AppSettings,
  AutomationStatus,
  FileKind,
  InstallerInfo,
  PeerInfo,
  SlotMode,
  Torrent,
  TorrentDetails,
  TorrentFile,
  TorrentOptions,
  TorrentSettings,
  TorrentState,
} from "./api.generated";

/** `null` when the app can run from where it is. */
export function installer(): Promise<InstallerInfo | null> {
  return invoke("installer");
}

/** The icon macOS gives to the Applications folder, as a PNG. */
export function applicationsIcon(): Promise<ArrayBuffer> {
  return invoke("applications_icon");
}

/** Copies this app to Applications. */
export function install(): Promise<void> {
  return invoke("install");
}

/** Quits the older app, if it is open, opens the installed one and quits this one. */
export function openInstalled(): Promise<void> {
  return invoke("open_installed");
}

export function listTorrents(): Promise<Torrent[]> {
  return invoke("list_torrents");
}

export function addTorrent(path: string): Promise<void> {
  return invoke("add_torrent", { path });
}

/** Takes a magnet link, an info hash or the address of a .torrent file. */
export function addLink(link: string): Promise<void> {
  return invoke("add_link", { link });
}

/** A link that was clicked in another app. Each one is returned once. */
export function takeLink(): Promise<string | null> {
  return invoke("take_link");
}

export function pauseTorrent(infoHash: string): Promise<void> {
  return invoke("pause_torrent", { infoHash });
}

export function resumeTorrent(infoHash: string): Promise<void> {
  return invoke("resume_torrent", { infoHash });
}

export function pauseAll(): Promise<void> {
  return invoke("pause_all");
}

export function resumeAll(): Promise<void> {
  return invoke("resume_all");
}

/** Verifies every piece of the torrent on disk again. */
export function recheckTorrent(infoHash: string): Promise<void> {
  return invoke("recheck_torrent", { infoHash });
}

/** `index` is the new place in the list, where the first ones download before the others. */
export function moveTorrent(infoHash: string, index: number): Promise<void> {
  return invoke("move_torrent", { infoHash, index });
}

/** Downloads over the files that were already there, and keeps the parts that match. */
export function reuseFiles(infoHash: string): Promise<void> {
  return invoke("reuse_files", { infoHash });
}

/** Downloads to another folder, for a torrent whose files were already there. */
export function changeFolder(infoHash: string, folder: string): Promise<void> {
  return invoke("change_folder", { infoHash, folder });
}

/** Moves the files of a torrent, which can take a while if the folder is in another disk. */
export function moveFiles(infoHash: string, folder: string): Promise<void> {
  return invoke("move_files", { infoHash, folder });
}

export function removeTorrent(
  infoHash: string,
  deleteFiles: boolean,
): Promise<void> {
  return invoke("remove_torrent", { infoHash, deleteFiles });
}

export function revealTorrent(infoHash: string): Promise<void> {
  return invoke("reveal_torrent", { infoHash });
}

export function torrentOptions(infoHash: string): Promise<TorrentOptions> {
  return invoke("torrent_options", { infoHash });
}

export function torrentDetails(infoHash: string): Promise<TorrentDetails> {
  return invoke("torrent_details", { infoHash });
}

export function updateTorrentSettings(
  infoHash: string,
  settings: TorrentSettings,
): Promise<void> {
  return invoke("update_torrent_settings", { infoHash, settings });
}

export function appSettings(): Promise<AppSettings> {
  return invoke("app_settings");
}

export function updateAppSettings(settings: AppSettings): Promise<void> {
  return invoke("update_app_settings", { settings });
}

/** Changes only the folder of new torrents, and keeps the other preferences. */
export function setDownloadFolder(folder: string): Promise<void> {
  return invoke("set_download_folder", { folder });
}

/** `null` if this version of the system does not support it. */
export function openAtLogin(): Promise<boolean | null> {
  return invoke("open_at_login");
}

export function setOpenAtLogin(enabled: boolean): Promise<void> {
  return invoke("set_open_at_login", { enabled });
}

export function automationStatus(): Promise<AutomationStatus> {
  return invoke("automation_status");
}

export function cancelAfterDownloads(): Promise<void> {
  return invoke("cancel_after_downloads");
}
