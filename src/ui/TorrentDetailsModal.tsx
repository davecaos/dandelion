import {
  ArrowsClockwiseIcon,
  CheckIcon,
  CopyIcon,
  FolderOpenIcon,
  MagnetIcon,
} from "@phosphor-icons/react";
import { useState } from "react";
import type { TorrentDetails } from "../api";
import Button from "../components/Button";
import { formatBytes } from "../format";

type Tab = "overview" | "files" | "peers";

interface Props {
  details: TorrentDetails;
  onRecheck: () => void;
  onReveal: () => void;
  onClose: () => void;
}

function TorrentDetailsModal({ details, onRecheck, onReveal, onClose }: Props) {
  const [tab, setTab] = useState<Tab>("overview");
  const [copied, setCopied] = useState<"hash" | "magnet" | null>(null);

  async function copy(kind: "hash" | "magnet", value: string) {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(kind);
      setTimeout(() => setCopied((cur) => (cur === kind ? null : cur)), 1500);
    } catch {
      // Clipboard API may be unavailable in restricted contexts.
    }
  }

  const percent =
    details.totalBytes > 0
      ? ((details.progressBytes / details.totalBytes) * 100).toFixed(1)
      : "0.0";

  return (
    <div className="space-y-4">
      <div
        className="flex gap-1 border-b border-line pb-2"
        role="tablist"
        aria-label="Torrent detail sections"
      >
        {(
          [
            ["overview", "Overview"],
            ["files", `Files (${details.files.length})`],
            [
              "peers",
              `Peers & Trackers (${details.peers.length}/${details.trackers.length})`,
            ],
          ] as const
        ).map(([value, label]) => (
          <button
            key={value}
            type="button"
            role="tab"
            aria-selected={tab === value}
            className={`rounded-md px-3 py-1 text-sm shadow-none ${
              tab === value
                ? "border-accent bg-accent text-white"
                : "border-transparent bg-transparent opacity-75 hover:opacity-100"
            }`}
            onClick={() => setTab(value)}
          >
            {label}
          </button>
        ))}
      </div>

      {tab === "overview" && (
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
          <dt className="opacity-70">Progress</dt>
          <dd>
            {percent}% ({formatBytes(details.progressBytes)} of{" "}
            {formatBytes(details.totalBytes)})
          </dd>
          <dt className="opacity-70">Uploaded</dt>
          <dd>
            {formatBytes(details.uploadedBytes)} (Ratio{" "}
            {details.ratio.toFixed(2)})
          </dd>
          <dt className="opacity-70">Pieces</dt>
          <dd>
            {details.pieceCount} × {formatBytes(details.pieceLength)}
          </dd>
          <dt className="opacity-70">Folder</dt>
          <dd className="break-all font-mono text-xs">{details.folder}</dd>
          <dt className="opacity-70">Info hash</dt>
          <dd className="flex items-center gap-2 break-all font-mono text-xs">
            <span>{details.infoHash}</span>
            <Button
              className="shrink-0 px-2 py-0.5 text-xs"
              onClick={() => copy("hash", details.infoHash)}
            >
              {copied === "hash" ? (
                <CheckIcon size={13} />
              ) : (
                <CopyIcon size={13} />
              )}
              {copied === "hash" ? "Copied" : "Copy"}
            </Button>
          </dd>
        </dl>
      )}

      {tab === "files" && (
        <ul className="max-h-[38vh] space-y-2 overflow-y-auto pr-1 text-sm">
          {details.files.map((file) => {
            const pct =
              file.bytes > 0 ? (file.downloadedBytes / file.bytes) * 100 : 100;
            return (
              <li
                key={file.id}
                className="rounded-lg border border-line bg-control px-3 py-2"
              >
                <div className="flex items-baseline justify-between gap-2">
                  <span className="min-w-0 flex-1 break-all font-medium">
                    {file.path}
                  </span>
                  <span className="shrink-0 text-xs opacity-75">
                    {pct.toFixed(1)}% · {formatBytes(file.downloadedBytes)} /{" "}
                    {formatBytes(file.bytes)}
                  </span>
                </div>
                <progress
                  className="mt-1.5 block h-1.5 w-full appearance-none text-accent [&::-webkit-progress-bar]:rounded-sm [&::-webkit-progress-bar]:bg-neutral-500/25 [&::-webkit-progress-value]:rounded-sm [&::-webkit-progress-value]:bg-current"
                  value={pct}
                  max={100}
                />
              </li>
            );
          })}
        </ul>
      )}

      {tab === "peers" && (
        <div className="max-h-[38vh] space-y-3 overflow-y-auto pr-1 text-sm">
          <div>
            <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide opacity-70">
              Trackers ({details.trackers.length})
            </h3>
            {details.trackers.length === 0 ? (
              <p className="text-xs opacity-60">
                No trackers (using DHT / local peer discovery).
              </p>
            ) : (
              <ul className="space-y-1 font-mono text-xs">
                {details.trackers.map((tracker) => (
                  <li
                    key={tracker}
                    className="truncate rounded-sm bg-control px-2 py-1"
                    title={tracker}
                  >
                    {tracker}
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div>
            <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide opacity-70">
              Peers ({details.peers.length})
            </h3>
            {details.peers.length === 0 ? (
              <p className="text-xs opacity-60">
                No connected peers right now.
              </p>
            ) : (
              <ul className="space-y-1 text-xs">
                {details.peers.map((peer) => (
                  <li
                    key={peer.addr}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-sm bg-control px-2 py-1"
                  >
                    <span className="font-mono">{peer.addr}</span>
                    <span className="opacity-75">
                      {peer.client ?? peer.state} · ↓
                      {formatBytes(peer.downloadedBytes)} ↑
                      {formatBytes(peer.uploadedBytes)}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line pt-3">
        <div className="flex flex-wrap gap-2">
          <Button
            className="px-3 py-1.5 text-sm"
            onClick={() => copy("magnet", details.magnetUri)}
          >
            {copied === "magnet" ? (
              <CheckIcon size={16} />
            ) : (
              <MagnetIcon size={16} />
            )}
            {copied === "magnet" ? "Magnet copied" : "Copy magnet"}
          </Button>
          <Button className="px-3 py-1.5 text-sm" onClick={onReveal}>
            <FolderOpenIcon size={16} />
            Show folder
          </Button>
          <Button className="px-3 py-1.5 text-sm" onClick={onRecheck}>
            <ArrowsClockwiseIcon size={16} />
            Force recheck
          </Button>
        </div>
        <Button className="px-3 py-1.5 text-sm" onClick={onClose}>
          Close
        </Button>
      </div>
    </div>
  );
}

export default TorrentDetailsModal;
