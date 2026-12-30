import type { Page } from "@playwright/test";
import type { Torrent, TorrentOptions } from "../src/api";

type Args = Record<string, unknown>;

declare global {
  interface Window {
    calls: [command: string, args: Args][];
  }
}

export interface Backend {
  torrents: Torrent[];
  /** The files the user picks in the system dialog. */
  picked: string[];
  options: TorrentOptions;
}

export function torrent(name: string, changes: Partial<Torrent> = {}): Torrent {
  return {
    infoHash: name,
    name,
    kind: "video",
    state: "downloading",
    totalBytes: 4096,
    progressBytes: 1024,
    downloadSpeed: 0,
    uploadSpeed: 0,
    peers: 0,
    eta: null,
    error: null,
    ...changes,
  };
}

/** Opens the app with a stand-in for the Rust side, and skips the loading animation. */
export async function openApp(page: Page, backend: Partial<Backend> = {}) {
  await page.addInitScript(
    ({ torrents, picked, options, added }) => {
      window.calls = [];
      const find = (args: Args) =>
        torrents.find(({ infoHash }) => infoHash === args.infoHash)!;
      const commands: Record<string, (args: Args) => unknown> = {
        list_torrents: () => structuredClone(torrents),
        "plugin:dialog|open": () => picked,
        add_torrent: ({ path }) => {
          if (path !== "/tmp/good.torrent") {
            throw "not a torrent file";
          }
          torrents.push(added);
        },
        pause_torrent: (args) => {
          find(args).state = "paused";
        },
        resume_torrent: (args) => {
          find(args).state = "downloading";
        },
        remove_torrent: (args) => {
          torrents.splice(torrents.indexOf(find(args)), 1);
        },
        reveal_torrent: () => null,
        torrent_options: () => options,
        update_torrent_settings: () => null,
      };
      Object.assign(window, {
        __TAURI_INTERNALS__: {
          invoke: async (command: string, args: Args) => {
            if (command !== "list_torrents") {
              window.calls.push([command, args]);
            }
            return commands[command](args);
          },
        },
      });
    },
    {
      torrents: [],
      picked: [],
      options: {
        settings: { downloadLimit: null, uploadLimit: null, onlyFiles: null },
        files: [],
      },
      added: torrent("good"),
      ...backend,
    },
  );
  await page.clock.install();
  await page.goto("/");
  await page.getByRole("status", { name: "Loading" }).locator("svg").waitFor();
  await page.clock.fastForward(3000);
}

export function calls(page: Page) {
  return page.evaluate(() => window.calls);
}
