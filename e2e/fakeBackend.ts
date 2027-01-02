import type { Page } from "@playwright/test";
import type {
  AppSettings,
  AutomationStatus,
  InstallerInfo,
  SlotMode,
  Torrent,
  TorrentDetails,
  TorrentOptions,
} from "../src/api";

type Args = Record<string, unknown>;

declare global {
  interface Window {
    calls: [command: string, args: Args][];
    openLink: (link: string) => void;
  }
}

export interface Backend {
  installer: InstallerInfo | null;
  installError: string | null;
  openError: string | null;
  /** How long the copy to Applications takes. */
  installMs: number;
  torrents: Torrent[];
  /** The files the user picks in the system dialog. */
  picked: string[];
  /** The folder the user picks in the system dialog. `null` if they cancel it. */
  pickedFolder: string | null;
  /** How long it takes to find the torrent of a link. */
  linkMs: number;
  /** How long it takes to copy the files of a torrent to another folder. */
  moveMs: number;
  /** A link that was clicked in another app. */
  openedLink: string | null;
  /** The torrent that is added. */
  added: Torrent;
  options: TorrentOptions;
  details: TorrentDetails | null;
  settings: AppSettings;
  opensAtLogin: boolean | null;
  /** Why the system does not tell whether the app opens at login. */
  loginReadError: string | null;
  /** Why the system does not let the app open at login. */
  loginError: string | null;
  automation: AutomationStatus;
}

export function torrent(name: string, changes: Partial<Torrent> = {}): Torrent {
  return {
    infoHash: name,
    name,
    kind: "video",
    state: "downloading",
    totalBytes: 4096,
    progressBytes: 1024,
    uploadedBytes: 0,
    ratio: 0,
    downloadSpeed: 0,
    uploadSpeed: 0,
    peers: 0,
    eta: null,
    error: null,
    ...changes,
  };
}

export function week(mode: SlotMode): SlotMode[][] {
  return Array.from({ length: 7 }, () => Array<SlotMode>(24).fill(mode));
}

/** The preferences of someone who has not chosen anything yet. */
export function firstRun(): AppSettings {
  return {
    afterDownloads: "nothing",
    scheduleEnabled: false,
    schedule: week("active"),
    maxDownloads: 3,
    downloadFolder: null,
    globalDownloadLimit: null,
    globalUploadLimit: null,
    altDownloadLimit: null,
    altUploadLimit: null,
    maxSeedRatio: null,
    maxSeedMinutes: null,
    minimizeToTray: false,
    notifyOnComplete: true,
    listenPort: null,
    enableUpnp: true,
    enableDht: true,
    bindInterface: null,
  };
}

async function fakeRust(page: Page, backend: Partial<Backend>) {
  await page.addInitScript(
    ({
      installer,
      installError,
      openError,
      installMs,
      torrents,
      picked,
      pickedFolder,
      linkMs,
      moveMs,
      openedLink,
      options,
      details,
      settings,
      opensAtLogin,
      loginReadError,
      loginError,
      automation,
      added,
    }) => {
      window.calls = [];
      window.openLink = (link) => {
        openedLink = link;
      };
      const find = (args: Args) =>
        torrents.find(({ infoHash }) => infoHash === args.infoHash)!;
      const commands: Record<string, (args: Args) => unknown> = {
        installer: () => installer,
        applications_icon: () =>
          Uint8Array.from(
            atob(
              "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            ),
            (character) => character.charCodeAt(0),
          ).buffer,
        install: async () => {
          await new Promise((resolve) => setTimeout(resolve, installMs));
          if (installError !== null) {
            throw installError;
          }
        },
        open_installed: () => {
          if (openError !== null) {
            throw openError;
          }
        },
        list_torrents: () => structuredClone(torrents),
        "plugin:dialog|open": ({ options }) =>
          (options as { directory?: boolean }).directory
            ? pickedFolder
            : picked,
        "plugin:path|resolve_directory": () => "/Users/ada/Downloads",
        add_torrent: ({ path }) => {
          if (path !== "/tmp/good.torrent") {
            throw "not a torrent file";
          }
          torrents.push(added);
        },
        add_link: async ({ link }) => {
          await new Promise((resolve) => setTimeout(resolve, linkMs));
          if (
            link !== "magnet:?xt=good" &&
            link !== "https://example.com/good.torrent"
          ) {
            throw "there is no torrent file at this address";
          }
          torrents.push(added);
        },
        take_link: () => {
          const link = openedLink;
          openedLink = null;
          return link;
        },
        pause_torrent: (args) => {
          find(args).state = "paused";
        },
        resume_torrent: (args) => {
          find(args).state = "downloading";
        },
        pause_all: () => {
          for (const item of torrents) {
            if (
              ["downloading", "seeding", "queued", "scheduled"].includes(
                item.state,
              )
            ) {
              item.state = "paused";
            }
          }
        },
        resume_all: () => {
          for (const item of torrents) {
            if (item.state === "paused") {
              item.state = "downloading";
            }
          }
        },
        recheck_torrent: (args) => {
          find(args).state = "checking";
        },
        move_torrent: (args) => {
          const [moved] = torrents.splice(torrents.indexOf(find(args)), 1);
          torrents.splice(args.index as number, 0, moved);
        },
        reuse_files: (args) => {
          Object.assign(find(args), { state: "downloading", error: null });
        },
        change_folder: (args) => {
          if (args.folder === "/Volumes/gone") {
            throw "the folder is not there";
          }
          const taken = args.folder === "/Users/ada/Movies";
          Object.assign(
            find(args),
            taken
              ? { error: "movie.mkv is already in /Users/ada/Movies" }
              : { state: "downloading", error: null },
          );
        },
        move_files: async (args) => {
          const moved = find(args);
          const { state } = moved;
          moved.state = "moving";
          await new Promise((resolve) => setTimeout(resolve, moveMs));
          moved.state = state;
          if (args.folder === "/Volumes/gone") {
            throw "the folder is not there";
          }
          options.folder = args.folder as string;
        },
        remove_torrent: (args) => {
          torrents.splice(torrents.indexOf(find(args)), 1);
        },
        reveal_torrent: () => null,
        torrent_options: () => options,
        torrent_details: (args) => {
          if (details !== null) {
            return details;
          }
          const item = find(args);
          return {
            infoHash: item.infoHash,
            name: item.name,
            magnetUri: `magnet:?xt=urn:btih:${item.infoHash}&dn=${encodeURIComponent(item.name)}`,
            folder: options.folder,
            totalBytes: item.totalBytes ?? 0,
            progressBytes: item.progressBytes,
            uploadedBytes: item.uploadedBytes,
            ratio: item.ratio,
            pieceLength: 262144,
            pieceCount: 16,
            trackers: ["udp://tracker.opentrackr.org:1337/announce"],
            peers: [
              {
                addr: "198.51.100.42:51413",
                state: "live",
                client: "qBittorrent 5.0",
                downloadedBytes: item.progressBytes,
                uploadedBytes: item.uploadedBytes,
                errors: 0,
              },
            ],
            files: options.files,
          };
        },
        update_torrent_settings: () => null,
        app_settings: () => settings,
        update_app_settings: (args) => {
          const changed = args.settings as AppSettings;
          if (changed.afterDownloads === "shutDown") {
            throw "not allowed to shut down";
          }
          Object.assign(settings, changed);
          automation.afterDownloads = settings.afterDownloads;
        },
        set_download_folder: ({ folder }) => {
          if (folder === "/Volumes/gone") {
            throw "the folder is not there";
          }
          settings.downloadFolder = folder as string;
        },
        open_at_login: () => {
          if (loginReadError !== null) {
            throw loginReadError;
          }
          return opensAtLogin;
        },
        set_open_at_login: ({ enabled }) => {
          if (loginError !== null) {
            throw loginError;
          }
          opensAtLogin = enabled as boolean;
        },
        automation_status: () => {
          const status = { ...automation };
          automation.failure = null;
          return status;
        },
        cancel_after_downloads: () => {
          automation.secondsLeft = null;
        },
      };
      Object.assign(window, {
        __TAURI_INTERNALS__: {
          invoke: async (command: string, args: Args) => {
            if (
              ![
                "installer",
                "applications_icon",
                "list_torrents",
                "take_link",
                "app_settings",
                "open_at_login",
                "plugin:path|resolve_directory",
                "automation_status",
              ].includes(command)
            ) {
              window.calls.push([command, args]);
            }
            return commands[command](args);
          },
        },
      });
    },
    {
      installer: null,
      installError: null,
      openError: null,
      installMs: 0,
      torrents: [],
      picked: [],
      pickedFolder: null,
      linkMs: 0,
      moveMs: 0,
      openedLink: null,
      options: {
        settings: { downloadLimit: null, uploadLimit: null, onlyFiles: null },
        folder: "/Users/ada/Downloads",
        files: [
          { id: 0, path: "movie.mkv", bytes: 4096, downloadedBytes: 1024 },
        ],
      },
      details: null,
      settings: { ...firstRun(), downloadFolder: "/Users/ada/Downloads" },
      opensAtLogin: false,
      loginReadError: null,
      loginError: null,
      automation: {
        afterDownloads: "nothing",
        secondsLeft: null,
        failure: null,
      },
      added: torrent("good"),
      ...backend,
    },
  );
}

/** Opens the app with a stand-in for the Rust side, up to when the loading animation fades out. */
export async function openFading(page: Page, backend: Partial<Backend> = {}) {
  await fakeRust(page, backend);
  await page.clock.install();
  await page.goto("/");
  await page.getByRole("status", { name: "Loading" }).locator("svg").waitFor();
  await page.clock.fastForward(3000);
}

/** Opens the app with a stand-in for the Rust side, and skips the loading animation. */
export async function openApp(page: Page, backend: Partial<Backend> = {}) {
  await openFading(page, backend);
  const loading = page.getByRole("status", { name: "Loading" });
  await loading.waitFor({ state: "hidden" });
}

/** Opens the app as if it were still in the disk image. */
export async function openInstaller(
  page: Page,
  backend: Pick<Backend, "installer"> & Partial<Backend>,
) {
  await fakeRust(page, backend);
  await page.goto("/");
}

/** Clicks a link in another app. */
export function openLink(page: Page, link: string) {
  return page.evaluate((link) => window.openLink(link), link);
}

export function calls(page: Page) {
  return page.evaluate(() => window.calls);
}
