import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { Torrent, TorrentState } from "../api";
import TorrentList from "./TorrentList";

const TORRENT: Torrent = {
  infoHash: "aaaa",
  name: "debian.iso",
  kind: "diskImage",
  state: "downloading",
  totalBytes: 4096,
  progressBytes: 1024,
  uploadedBytes: 0,
  ratio: 0,
  downloadSpeed: 2048,
  uploadSpeed: 512,
  peers: 1,
  eta: "5m",
  error: null,
};

afterEach(cleanup);

function renderTorrent(changes: Partial<Torrent> = {}) {
  const torrent = { ...TORRENT, ...changes };
  const callbacks = {
    onReveal: vi.fn(),
    onAsk: vi.fn(),
    onPause: vi.fn(),
    onResume: vi.fn(),
    onRemove: vi.fn(),
    onDetails: vi.fn(),
    onSettings: vi.fn(),
    onMove: vi.fn(),
  };
  render(<TorrentList torrents={[torrent]} {...callbacks} />);
  return { torrent, callbacks };
}

test("shows the progress of a download", () => {
  renderTorrent();

  for (const text of [
    "Downloading",
    "25.0%",
    "1.0 KiB of 4.0 KiB",
    "2.0 KiB/s",
    "512 B/s",
    "1 peer",
    "5m left",
  ]) {
    expect(screen.getByText(text)).toBeDefined();
  }
});

test("shows share ratio while seeding or after uploading", () => {
  renderTorrent({ state: "seeding", uploadedBytes: 6144, ratio: 1.5 });

  expect(screen.getByText("Ratio 1.50")).toBeDefined();
});

test("hides speeds, peers and time left while paused", () => {
  renderTorrent({ state: "paused" });

  expect(screen.getByText("1.0 KiB of 4.0 KiB")).toBeDefined();
  expect(screen.queryByTitle("Download speed")).toBeNull();
  expect(screen.queryByText("1 peer")).toBeNull();
  expect(screen.queryByText("5m left")).toBeNull();
});

test("tells a torrent that waits for the schedule from a paused one", () => {
  renderTorrent({ state: "scheduled" });

  expect(screen.getByText("Waiting for schedule")).toBeDefined();
  expect(screen.queryByText("Paused")).toBeNull();
  expect(screen.queryByTitle("Download speed")).toBeNull();
});

test("shows only the size while checking the files", () => {
  renderTorrent({ state: "checking" });

  expect(screen.getByText("Checking files")).toBeDefined();
  expect(screen.getByText("4.0 KiB")).toBeDefined();
});

test("shows no size while the files of a magnet link are not known", () => {
  renderTorrent({ state: "searching", totalBytes: null, progressBytes: 0 });

  expect(screen.getByText("Searching")).toBeDefined();
  expect(screen.queryByText(/%| of /)).toBeNull();
});

test("shows which files are already there", () => {
  const error = "debian.iso is already in /Downloads";
  renderTorrent({ state: "asking", error });

  expect(screen.getByText("Waiting for your answer")).toBeDefined();
  expect(screen.getByText("4.0 KiB")).toBeDefined();
  expect(screen.getByText(error)).toBeDefined();
});

test("shows how much is copied while moving the files", () => {
  renderTorrent({ state: "moving", progressBytes: 1024 });

  expect(screen.getByText("Moving files")).toBeDefined();
  expect(screen.getByText("1.0 KiB of 4.0 KiB")).toBeDefined();
});

test("shows what went wrong with a torrent in danger color", () => {
  renderTorrent({ state: "error", error: "disk is full" });

  expect(screen.getByText("Error")).toBeDefined();
  expect(screen.getByText("disk is full")).toBeDefined();
  const bar = screen.getByRole("progressbar");
  expect(bar.className).toContain("text-danger");
});

test("shows an empty torrent at 0%", () => {
  renderTorrent({ totalBytes: 0, progressBytes: 0 });

  expect(screen.getByText("0.0%")).toBeDefined();
});

test.each<[TorrentState, string[], Partial<Torrent>?]>([
  ["downloading", ["Pause", "Remove", "Details", "Settings"]],
  ["seeding", ["Pause", "Remove", "Details", "Settings"]],
  ["scheduled", ["Pause", "Remove", "Details", "Settings"]],
  ["queued", ["Pause", "Remove", "Details", "Settings"]],
  ["paused", ["Resume", "Remove", "Details", "Settings"]],
  ["checking", ["Remove", "Details", "Settings"]],
  ["error", ["Remove", "Details", "Settings"]],
  ["asking", ["Remove"]],
  ["moving", []],
  ["searching", ["Remove"], { totalBytes: null }],
  ["error", ["Remove"], { totalBytes: null }],
])("offers the right buttons when %s", (state, expected, changes) => {
  renderTorrent({ state, ...changes });

  const labels = screen
    .getAllByRole("button")
    .flatMap((button) => button.getAttribute("aria-label") ?? []);
  expect(labels).toEqual(expected);
});

test.each([
  ["Pause", "downloading", "onPause"],
  ["Resume", "paused", "onResume"],
  ["Remove", "downloading", "onRemove"],
  ["Details", "downloading", "onDetails"],
  ["Settings", "downloading", "onSettings"],
  [/debian\.iso/, "downloading", "onReveal"],
  [/debian\.iso/, "asking", "onAsk"],
] as const)("clicking %s runs only its action", async (name, state, action) => {
  const { torrent, callbacks } = renderTorrent({ state });

  await userEvent.click(screen.getByRole("button", { name }));

  for (const [key, callback] of Object.entries(callbacks)) {
    expect(callback.mock.calls, key).toEqual(key === action ? [[torrent]] : []);
  }
});

test.each<Partial<Torrent>>([
  { state: "searching", totalBytes: null },
  { state: "moving" },
])("clicking a torrent without files to show does nothing", async (changes) => {
  const { callbacks } = renderTorrent(changes);

  await userEvent.click(screen.getByRole("button", { name: /debian\.iso/ }));

  for (const [key, callback] of Object.entries(callbacks)) {
    expect(callback, key).not.toHaveBeenCalled();
  }
});
