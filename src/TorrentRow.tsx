import {
  ArrowDownIcon,
  ArrowUpIcon,
  ClockIcon,
  DiscIcon,
  DotsThreeVerticalIcon,
  FileArchiveIcon,
  FileAudioIcon,
  FileIcon,
  FileImageIcon,
  FileTextIcon,
  FileVideoIcon,
  FolderIcon,
  PauseIcon,
  PlayIcon,
  TrashIcon,
  UsersIcon,
} from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";
import type { FileKind, Torrent, TorrentState } from "./api";
import { formatBytes } from "./format";

const STATE_LABELS: Record<TorrentState, string> = {
  checking: "Checking files",
  downloading: "Downloading",
  seeding: "Seeding",
  paused: "Paused",
  error: "Error",
};

const KIND_ICONS: Record<FileKind, Icon> = {
  folder: FolderIcon,
  video: FileVideoIcon,
  audio: FileAudioIcon,
  image: FileImageIcon,
  document: FileTextIcon,
  archive: FileArchiveIcon,
  diskImage: DiscIcon,
  other: FileIcon,
};

interface Props {
  torrent: Torrent;
  onReveal: () => void;
  onPause: () => void;
  onResume: () => void;
  onRemove: () => void;
  onSettings: () => void;
}

function TorrentRow({
  torrent,
  onReveal,
  onPause,
  onResume,
  onRemove,
  onSettings,
}: Props) {
  const KindIcon = KIND_ICONS[torrent.kind];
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
      <button
        className="torrent-reveal"
        onClick={onReveal}
        title="Show in folder"
      >
        <KindIcon className="torrent-kind" size={36} />
        <span className="torrent-details">
          <span className="torrent-name" title={torrent.name}>
            {torrent.name}
          </span>
          <progress value={percent} max={100} />
          <span className="torrent-stats">
            <span>{STATE_LABELS[torrent.state]}</span>
            <span>{percent.toFixed(1)}%</span>
            <span>
              {showsDownloaded
                ? `${formatBytes(torrent.progressBytes)} of ${size}`
                : size}
            </span>
            {active && (
              <>
                <span title="Download speed">
                  <ArrowDownIcon />
                  {formatBytes(torrent.downloadSpeed)}/s
                </span>
                <span title="Upload speed">
                  <ArrowUpIcon />
                  {formatBytes(torrent.uploadSpeed)}/s
                </span>
                <span>
                  <UsersIcon />
                  {torrent.peers} {torrent.peers === 1 ? "peer" : "peers"}
                </span>
              </>
            )}
            {torrent.state === "downloading" && torrent.eta && (
              <span>
                <ClockIcon />
                {torrent.eta} left
              </span>
            )}
          </span>
          {torrent.error && (
            <span className="torrent-error-message">{torrent.error}</span>
          )}
        </span>
      </button>
      <div className="torrent-actions">
        {active && (
          <button
            className="icon-button"
            onClick={onPause}
            title="Pause"
            aria-label="Pause"
          >
            <PauseIcon size={18} />
          </button>
        )}
        {torrent.state === "paused" && (
          <button
            className="icon-button"
            onClick={onResume}
            title="Resume"
            aria-label="Resume"
          >
            <PlayIcon size={18} />
          </button>
        )}
        <button
          className="icon-button"
          onClick={onRemove}
          title="Remove from the list. Downloaded files are kept."
          aria-label="Remove"
        >
          <TrashIcon size={18} />
        </button>
        <button
          className="icon-button"
          onClick={onSettings}
          title="Settings"
          aria-label="Settings"
        >
          <DotsThreeVerticalIcon size={18} weight="bold" />
        </button>
      </div>
    </li>
  );
}

export default TorrentRow;
