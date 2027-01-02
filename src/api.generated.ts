// Auto-verified by `cargo test` via ts-rs. Do not diverge from Rust IPC types.

export type TorrentState = "checking" | "downloading" | "seeding" | "scheduled" | "queued" | "paused" | "searching" | "asking" | "moving" | "error";

export type FileKind = "folder" | "video" | "audio" | "image" | "document" | "archive" | "diskImage" | "other";

export type Torrent = { infoHash: string, name: string, kind: FileKind, state: TorrentState, 
/**
 * `None` until the files of a magnet link are known.
 */
totalBytes: number | null, progressBytes: number, uploadedBytes: number, ratio: number, downloadSpeed: number, uploadSpeed: number, peers: number, eta: string | null, error: string | null, };

export type TorrentSettings = { 
/**
 * In bytes per second.
 */
downloadLimit: number | null, 
/**
 * In bytes per second.
 */
uploadLimit: number | null, 
/**
 * Positions in the file list of the torrent.
 */
onlyFiles: Array<number> | null, };

export type TorrentFile = { id: number, path: string, bytes: number, downloadedBytes: number, };

export type TorrentOptions = { settings: TorrentSettings, 
/**
 * The one that was chosen for the torrent.
 */
folder: string, files: Array<TorrentFile>, };

export type PeerInfo = { addr: string, state: string, client: string | null, downloadedBytes: number, uploadedBytes: number, errors: number, };

export type TorrentDetails = { infoHash: string, name: string, magnetUri: string, folder: string, totalBytes: number, progressBytes: number, uploadedBytes: number, ratio: number, pieceLength: number, pieceCount: number, trackers: Array<string>, peers: Array<PeerInfo>, files: Array<TorrentFile>, };

export type AfterDownloads = "nothing" | "quit" | "sleep" | "shutDown";

export type SlotMode = "active" | "slow" | "downloading" | "seeding" | "off";

export type AppSettings = { afterDownloads: AfterDownloads, scheduleEnabled: boolean, 
/**
 * By day, starting on Monday, and then by hour, in local time.
 */
schedule: SlotMode[][], 
/**
 * How many torrents download at the same time. `None` means no limit.
 */
maxDownloads: number | null, 
/**
 * Where new torrents download to. `None` until the user answers.
 */
downloadFolder: string | null, 
/**
 * Global download limit in bytes per second. `None` means no limit.
 */
globalDownloadLimit: number | null, 
/**
 * Global upload limit in bytes per second. `None` means no limit.
 */
globalUploadLimit: number | null, 
/**
 * Alternative download limit in bytes per second during `SlotMode::Slow` hours.
 */
altDownloadLimit: number | null, 
/**
 * Alternative upload limit in bytes per second during `SlotMode::Slow` hours.
 */
altUploadLimit: number | null, 
/**
 * Pause a seeding torrent once its share ratio reaches this value.
 */
maxSeedRatio: number | null, 
/**
 * Pause a seeding torrent once it has seeded for this many minutes.
 */
maxSeedMinutes: number | null, 
/**
 * Keep running in the system tray when closing the main window.
 */
minimizeToTray: boolean, 
/**
 * Show a desktop notification when a torrent finishes downloading.
 */
notifyOnComplete: boolean, 
/**
 * Fixed TCP listen port (`None` picks the first free port in 4240..4259). Takes effect on restart.
 */
listenPort: number | null, 
/**
 * Ask the router to forward the listen port over UPnP. Takes effect on restart.
 */
enableUpnp: boolean, 
/**
 * Enable DHT for finding peers without trackers. Takes effect on restart.
 */
enableDht: boolean, 
/**
 * Network interface to bind to (e.g. a VPN tunnel like `utun4` or `tun0`). Takes effect on restart.
 */
bindInterface: string | null, };

export type AutomationStatus = { afterDownloads: AfterDownloads, 
/**
 * Until the action is done. `None` when there is no countdown.
 */
secondsLeft: number | null, 
/**
 * Something that went wrong in the background. Each failure is reported once.
 */
failure: string | null, };

export type InstallerInfo = { 
/**
 * Whether there is already a Dandelion in Applications.
 */
replaces: boolean, };
