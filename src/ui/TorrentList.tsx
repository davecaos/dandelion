import type { Icon } from "@phosphor-icons/react";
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
  InfoIcon,
  PauseIcon,
  PlayIcon,
  TrashIcon,
  UsersIcon,
} from "@phosphor-icons/react";
import type { FileKind, Torrent, TorrentState } from "../api";
import IconButton from "../components/IconButton";
import Row from "../components/Row";
import SortableList from "../components/SortableList";
import { formatBytes } from "../format";

const STATE_LABELS: Record<TorrentState, string> = {
  searching: "Searching",
  asking: "Waiting for your answer",
  checking: "Checking files",
  downloading: "Downloading",
  seeding: "Seeding",
  scheduled: "Waiting for schedule",
  queued: "Queued",
  paused: "Paused",
  moving: "Moving files",
  error: "Error",
};

const STATE_COLORS: Record<TorrentState, string> = {
  searching: "text-checking",
  asking: "text-paused",
  checking: "text-checking",
  downloading: "text-accent",
  seeding: "text-seeding",
  scheduled: "text-paused",
  queued: "text-paused",
  paused: "text-paused",
  moving: "text-checking",
  error: "text-danger",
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

/** What a click on the row does, if anything, and how its tooltip says it. */
function rowAction(
  torrent: Torrent,
  sortable: boolean,
  onReveal: Props["onReveal"],
  onAsk: Props["onAsk"],
) {
  const dragHint = sortable ? ", or drag to change its priority" : "";
  if (torrent.totalBytes === null || torrent.state === "moving") {
    return {
      tooltip: sortable ? "Drag to change its priority" : "",
      onClick: () => {},
    };
  }
  if (torrent.state === "asking") {
    return {
      tooltip: `Choose what to do${dragHint}`,
      onClick: () => onAsk(torrent),
    };
  }
  return {
    tooltip: `Show in folder${dragHint}`,
    onClick: () => onReveal(torrent),
  };
}

function TorrentProgress({ torrent }: { torrent: Torrent }) {
  const percent = torrent.totalBytes
    ? (torrent.progressBytes / torrent.totalBytes) * 100
    : 0;
  // progressBytes counts verified bytes while checking and is unknown in the others.
  const showsDownloaded = !["checking", "asking", "error"].includes(
    torrent.state,
  );
  const showsRatio =
    torrent.totalBytes !== null &&
    (torrent.uploadedBytes > 0 || torrent.state === "seeding");

  return (
    <>
      <progress
        className={`mt-2 mb-1 block h-2 w-full appearance-none [&::-webkit-progress-bar]:rounded-sm [&::-webkit-progress-bar]:bg-neutral-500/25 [&::-webkit-progress-value]:rounded-sm [&::-webkit-progress-value]:bg-current ${STATE_COLORS[torrent.state]}`}
        value={percent}
        max={100}
      />
      <span className="flex flex-wrap gap-x-4 text-sm opacity-80 *:inline-flex *:items-center *:gap-1">
        <span>{STATE_LABELS[torrent.state]}</span>
        {torrent.totalBytes !== null && (
          <>
            <span>{percent.toFixed(1)}%</span>
            <span>
              {showsDownloaded && `${formatBytes(torrent.progressBytes)} of `}
              {formatBytes(torrent.totalBytes)}
            </span>
          </>
        )}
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
        {showsRatio && (
          <span title={`Uploaded ${formatBytes(torrent.uploadedBytes)}`}>
            Ratio {torrent.ratio.toFixed(2)}
          </span>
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
  sortable?: boolean;
  onReveal: (torrent: Torrent) => void;
  /** Asks what to do with the files that are already there. */
  onAsk: (torrent: Torrent) => void;
  onPause: (torrent: Torrent) => void;
  onResume: (torrent: Torrent) => void;
  onRemove: (torrent: Torrent) => void;
  onDetails: (torrent: Torrent) => void;
  onSettings: (torrent: Torrent) => void;
  onMove: (torrent: Torrent, index: number) => void;
}

function TorrentList({
  torrents,
  sortable = true,
  onReveal,
  onAsk,
  onPause,
  onResume,
  onRemove,
  onDetails,
  onSettings,
  onMove,
}: Props) {
  function row(torrent: Torrent) {
    const KindIcon = KIND_ICONS[torrent.kind];
    const hasDetails =
      torrent.totalBytes !== null &&
      !["asking", "moving"].includes(torrent.state);
    return (
      <Row
        icon={
          <KindIcon
            className={`shrink-0 ${STATE_COLORS[torrent.state]}`}
            size={36}
          />
        }
        title={torrent.name}
        {...rowAction(torrent, sortable, onReveal, onAsk)}
        actions={
          <>
            {(isActive(torrent.state) || isWaiting(torrent.state)) && (
              <IconButton label="Pause" onClick={() => onPause(torrent)}>
                <PauseIcon size={18} />
              </IconButton>
            )}
            {torrent.state === "paused" && (
              <IconButton label="Resume" onClick={() => onResume(torrent)}>
                <PlayIcon size={18} />
              </IconButton>
            )}
            {torrent.state !== "moving" && (
              <IconButton label="Remove" onClick={() => onRemove(torrent)}>
                <TrashIcon size={18} />
              </IconButton>
            )}
            {hasDetails && (
              <IconButton label="Details" onClick={() => onDetails(torrent)}>
                <InfoIcon size={18} />
              </IconButton>
            )}
            {hasDetails && (
              <IconButton label="Settings" onClick={() => onSettings(torrent)}>
                <DotsThreeVerticalIcon size={18} weight="bold" />
              </IconButton>
            )}
          </>
        }
      >
        <TorrentProgress torrent={torrent} />
      </Row>
    );
  }

  if (!sortable) {
    return (
      <ul className="space-y-3">
        {torrents.map((torrent) => (
          <li key={torrent.infoHash}>{row(torrent)}</li>
        ))}
      </ul>
    );
  }

  return (
    <SortableList
      items={torrents.map((torrent) => ({
        id: torrent.infoHash,
        content: row(torrent),
      }))}
      onMove={(id, index) =>
        onMove(torrents.find(({ infoHash }) => infoHash === id)!, index)
      }
    />
  );
}

export default TorrentList;
