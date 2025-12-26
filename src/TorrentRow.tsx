import type { Torrent, TorrentState } from "./api";
import { formatBytes } from "./format";

const STATE_LABELS: Record<TorrentState, string> = {
  checking: "Checking files",
  downloading: "Downloading",
  seeding: "Seeding",
  paused: "Paused",
  error: "Error",
};

interface Props {
  torrent: Torrent;
  onPause: () => void;
  onResume: () => void;
  onRemove: () => void;
}

function TorrentRow({ torrent, onPause, onResume, onRemove }: Props) {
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
    <li className={`torrent torrent-${torrent.state}`}>
      <div className="torrent-header">
        <span className="torrent-name" title={torrent.name}>
          {torrent.name}
        </span>
        <div className="torrent-actions">
          {active && <button onClick={onPause}>Pause</button>}
          {torrent.state === "paused" && (
            <button onClick={onResume}>Resume</button>
          )}
          <button
            onClick={onRemove}
            title="Remove from the list. Downloaded files are kept."
          >
            Remove
          </button>
        </div>
      </div>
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
      {torrent.error && (
        <p className="torrent-error-message">{torrent.error}</p>
      )}
    </li>
  );
}

export default TorrentRow;
