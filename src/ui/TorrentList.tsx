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
import type { FileKind, Torrent, TorrentState } from "../api";
import Row from "../components/Row";
import SortableList from "../components/SortableList";
import { formatBytes } from "../format";

const STATE_LABELS: Record<TorrentState, string> = {
  checking: "Checking files",
  downloading: "Downloading",
  seeding: "Seeding",
  scheduled: "Waiting for schedule",
  queued: "Queued",
  paused: "Paused",
  error: "Error",
};

const STATE_COLORS: Record<TorrentState, string> = {
  checking: "text-checking",
  downloading: "text-accent",
  seeding: "text-seeding",
  scheduled: "text-paused",
  queued: "text-paused",
  paused: "text-paused",
  error: "text-accent",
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

function isActive(state: TorrentState) {
  return state === "downloading" || state === "seeding";
}

function isWaiting(state: TorrentState) {
  return state === "scheduled" || state === "queued";
}

function TorrentProgress({ torrent }: { torrent: Torrent }) {
  const percent =
    torrent.totalBytes > 0
      ? (torrent.progressBytes / torrent.totalBytes) * 100
      : 0;
  // progressBytes counts verified bytes while checking and is unknown after an error.
  const showsDownloaded =
    torrent.state !== "checking" && torrent.state !== "error";
  const size = formatBytes(torrent.totalBytes);

  return (
    <>
      <progress
        className={`mt-2 mb-1 block h-2 w-full appearance-none [&::-webkit-progress-bar]:rounded-sm [&::-webkit-progress-bar]:bg-neutral-500/25 [&::-webkit-progress-value]:rounded-sm [&::-webkit-progress-value]:bg-current ${STATE_COLORS[torrent.state]}`}
        value={percent}
        max={100}
      />
      <span className="flex flex-wrap gap-x-4 text-sm opacity-80 *:inline-flex *:items-center *:gap-1">
        <span>{STATE_LABELS[torrent.state]}</span>
        <span>{percent.toFixed(1)}%</span>
        <span>
          {showsDownloaded
            ? `${formatBytes(torrent.progressBytes)} of ${size}`
            : size}
        </span>
        {isActive(torrent.state) && (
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
        <span className="mt-1 block text-sm wrap-anywhere text-danger">
          {torrent.error}
        </span>
      )}
    </>
  );
}

interface Props {
  torrents: Torrent[];
  onReveal: (torrent: Torrent) => void;
  onPause: (torrent: Torrent) => void;
  onResume: (torrent: Torrent) => void;
  onRemove: (torrent: Torrent) => void;
  onSettings: (torrent: Torrent) => void;
  onMove: (torrent: Torrent, index: number) => void;
}

function TorrentList({
  torrents,
  onReveal,
  onPause,
  onResume,
  onRemove,
  onSettings,
  onMove,
}: Props) {
  function row(torrent: Torrent) {
    const KindIcon = KIND_ICONS[torrent.kind];
    return (
      <Row
        icon={
          <KindIcon
            className={`shrink-0 ${STATE_COLORS[torrent.state]}`}
            size={36}
          />
        }
        title={torrent.name}
        tooltip="Show in folder, or drag to change its priority"
        onClick={() => onReveal(torrent)}
        actions={
          <>
            {(isActive(torrent.state) || isWaiting(torrent.state)) && (
              <button
                className="p-2"
                onClick={() => onPause(torrent)}
                title="Pause"
                aria-label="Pause"
              >
                <PauseIcon size={18} />
              </button>
            )}
            {torrent.state === "paused" && (
              <button
                className="p-2"
                onClick={() => onResume(torrent)}
                title="Resume"
                aria-label="Resume"
              >
                <PlayIcon size={18} />
              </button>
            )}
            <button
              className="p-2"
              onClick={() => onRemove(torrent)}
              title="Remove"
              aria-label="Remove"
            >
              <TrashIcon size={18} />
            </button>
            <button
              className="p-2"
              onClick={() => onSettings(torrent)}
              title="Settings"
              aria-label="Settings"
            >
              <DotsThreeVerticalIcon size={18} weight="bold" />
            </button>
          </>
        }
      >
        <TorrentProgress torrent={torrent} />
      </Row>
    );
  }

  return (
    <SortableList
      items={torrents.map((torrent) => ({
        id: torrent.infoHash,
        content: row(torrent),
      }))}
      onMove={(id, index) =>
        onMove(
          torrents.find(({ infoHash }) => infoHash === id)!,
          index,
        )
      }
    />
  );
}

export default TorrentList;
