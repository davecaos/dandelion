import type { Torrent, TorrentState } from "./api";
import { formatBytes } from "./format";

const STATE_LABELS: Record<TorrentState, string> = {
  checking: "Checking files",
  downloading: "Downloading",
  seeding: "Seeding",
  paused: "Paused",
  error: "Error",
};

function TorrentRow({ torrent }: { torrent: Torrent }) {
  const percent =
    torrent.totalBytes > 0
      ? (torrent.progressBytes / torrent.totalBytes) * 100
      : 0;
  const active = torrent.state === "downloading" || torrent.state === "seeding";
  // progressBytes counts verified bytes while checking and is unknown after an error.
  const showsDownloaded =
    torrent.state !== "checking" && torrent.state !== "error";
  const size = formatBytes(torrent.totalBytes);

  return (
    <li className="torrent">
      <span className="torrent-name" title={torrent.name}>
        {torrent.name}
      </span>
      <progress value={percent} max={100} />
      <div className="torrent-stats">
        <span>{STATE_LABELS[torrent.state]}</span>
        <span>{percent.toFixed(1)}%</span>
        <span>
          {showsDownloaded
            ? `${formatBytes(torrent.progressBytes)} of ${size}`
            : size}
        </span>
        {active && (
          <>
            <span>↓ {formatBytes(torrent.downloadSpeed)}/s</span>
            <span>↑ {formatBytes(torrent.uploadSpeed)}/s</span>
            <span>
              {torrent.peers} {torrent.peers === 1 ? "peer" : "peers"}
            </span>
          </>
        )}
        {torrent.state === "downloading" && torrent.eta && (
          <span>{torrent.eta} left</span>
        )}
      </div>
    </li>
  );
}

export default TorrentRow;
