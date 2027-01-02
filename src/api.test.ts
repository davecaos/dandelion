import { mockIPC } from "@tauri-apps/api/mocks";
import { expect, test } from "vitest";
import * as api from "./api";
import calls from "./api.calls.json";

const HASH = "a".repeat(40);

const DAY: api.SlotMode[] = [
  ...Array<api.SlotMode>(8).fill("off"),
  ...Array<api.SlotMode>(4).fill("active"),
  ...Array<api.SlotMode>(4).fill("slow"),
  ...Array<api.SlotMode>(4).fill("downloading"),
  ...Array<api.SlotMode>(4).fill("seeding"),
];

const CALL: Record<keyof typeof api, () => Promise<unknown>> = {
  installer: () => api.installer(),
  applicationsIcon: () => api.applicationsIcon(),
  install: () => api.install(),
  openInstalled: () => api.openInstalled(),
  listTorrents: () => api.listTorrents(),
  addTorrent: () => api.addTorrent("missing.torrent"),
  addLink: () => api.addLink("ftp://example.com/a.torrent"),
  takeLink: () => api.takeLink(),
  pauseTorrent: () => api.pauseTorrent(HASH),
  resumeTorrent: () => api.resumeTorrent(HASH),
  pauseAll: () => api.pauseAll(),
  resumeAll: () => api.resumeAll(),
  recheckTorrent: () => api.recheckTorrent(HASH),
  moveTorrent: () => api.moveTorrent(HASH, 1),
  reuseFiles: () => api.reuseFiles(HASH),
  changeFolder: () => api.changeFolder(HASH, "missing"),
  moveFiles: () => api.moveFiles(HASH, "missing"),
  removeTorrent: () => api.removeTorrent(HASH, true),
  revealTorrent: () => api.revealTorrent(HASH),
  torrentOptions: () => api.torrentOptions(HASH),
  torrentDetails: () => api.torrentDetails(HASH),
  updateTorrentSettings: () =>
    api.updateTorrentSettings(HASH, {
      downloadLimit: 65536,
      uploadLimit: 32768,
      onlyFiles: [1],
    }),
  appSettings: () => api.appSettings(),
  updateAppSettings: () =>
    api.updateAppSettings({
      afterDownloads: "quit",
      scheduleEnabled: true,
      schedule: Array<api.SlotMode[]>(7).fill(DAY),
      maxDownloads: 5,
      downloadFolder: "missing",
      globalDownloadLimit: 131072,
      globalUploadLimit: 65536,
      altDownloadLimit: 32768,
      altUploadLimit: 16384,
      maxSeedRatio: 2.0,
      maxSeedMinutes: 120,
      minimizeToTray: true,
      notifyOnComplete: true,
      listenPort: 51413,
      enableUpnp: true,
      enableDht: true,
      bindInterface: "utun4",
    }),
  setDownloadFolder: () => api.setDownloadFolder("missing"),
  openAtLogin: () => api.openAtLogin(),
  setOpenAtLogin: () => api.setOpenAtLogin(true),
  automationStatus: () => api.automationStatus(),
  cancelAfterDownloads: () => api.cancelAfterDownloads(),
};

// The tests of src-tauri/src/commands.rs send the same file to the real commands.
test("sends the calls that the Rust tests check", async () => {
  const sent: Record<string, unknown> = {};
  mockIPC((command, args) => {
    sent[command] = args;
  });

  for (const call of Object.values(CALL)) {
    await call();
  }

  expect(sent).toStrictEqual(calls);
});
