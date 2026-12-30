import { invoke } from "@tauri-apps/api/core";

export type TorrentState =
  | "checking"
  | "downloading"
  | "seeding"
  | "paused"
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
  totalBytes: number;
  progressBytes: number;
  downloadSpeed: number;
  uploadSpeed: number;
  peers: number;
  eta: string | null;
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
  files: TorrentFile[];
}

export function listTorrents(): Promise<Torrent[]> {
  return invoke("list_torrents");
}

export function addTorrent(path: string): Promise<void> {
  return invoke("add_torrent", { path });
}

export function pauseTorrent(infoHash: string): Promise<void> {
  return invoke("pause_torrent", { infoHash });
}

export function resumeTorrent(infoHash: string): Promise<void> {
  return invoke("resume_torrent", { infoHash });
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
