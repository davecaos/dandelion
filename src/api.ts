import { invoke } from "@tauri-apps/api/core";

export type TorrentState =
  | "searching"
  | "asking"
  | "checking"
  | "downloading"
  | "seeding"
  | "scheduled"
  | "queued"
  | "paused"
  | "moving"
  | "error";

export type FileKind =
  | "folder"
  | "video"
  | "audio"
  | "image"
  | "document"
  | "archive"
  | "diskImage"
  | "other";

export interface Torrent {
  infoHash: string;
  name: string;
  kind: FileKind;
  state: TorrentState;
  /** `null` until the files of a magnet link are known. */
  totalBytes: number | null;
  progressBytes: number;
  downloadSpeed: number;
  uploadSpeed: number;
  peers: number;
  eta: string | null;
  /** What went wrong or, while asking, which files are already there. */
  error: string | null;
}

export interface TorrentSettings {
  /** In bytes per second. `null` means no limit. */
  downloadLimit: number | null;
  /** In bytes per second. `null` means no limit. */
  uploadLimit: number | null;
  /** Ids of the files to download. `null` means every file. */
  onlyFiles: number[] | null;
}

export interface TorrentFile {
  id: number;
  path: string;
  bytes: number;
}

export interface TorrentOptions {
  settings: TorrentSettings;
  /** Where its files are, or the folder that it has there. */
  folder: string;
  files: TorrentFile[];
}

export type AfterDownloads = "nothing" | "quit" | "sleep" | "shutDown";

export type SlotMode = "active" | "downloading" | "seeding" | "off";

export interface AppSettings {
  afterDownloads: AfterDownloads;
  scheduleEnabled: boolean;
  /** By day, starting on Monday, and then by hour, in local time. */
  schedule: SlotMode[][];
  /** How many torrents download at the same time. `null` means no limit. */
  maxDownloads: number | null;
  /** Where new torrents download to. `null` until the user answers. */
  downloadFolder: string | null;
}

export interface AutomationStatus {
  afterDownloads: AfterDownloads;
  /** Until the action is done. `null` when there is no countdown. */
  secondsLeft: number | null;
  /** Something that went wrong in the background. Each failure is reported once. */
  failure: string | null;
}

export interface InstallerInfo {
  /** Whether there is already a Dandelion in Applications. */
  replaces: boolean;
}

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
