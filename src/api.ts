import { invoke } from "@tauri-apps/api/core";

export type TorrentState =
  | "checking"
  | "downloading"
  | "seeding"
  | "paused"
  | "error";

export interface Torrent {
  infoHash: string;
  name: string;
  state: TorrentState;
  totalBytes: number;
  progressBytes: number;
  downloadSpeed: number;
  uploadSpeed: number;
  peers: number;
  eta: string | null;
  error: string | null;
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

export function removeTorrent(infoHash: string): Promise<void> {
  return invoke("remove_torrent", { infoHash });
}
