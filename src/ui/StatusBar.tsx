import {
  ArrowDownIcon,
  ArrowUpIcon,
  PauseIcon,
  PlayIcon,
} from "@phosphor-icons/react";
import type { Torrent } from "../api";
import Button from "../components/Button";
import { formatBytes } from "../format";

interface Props {
  torrents: Torrent[];
  onPauseAll: () => void;
  onResumeAll: () => void;
}

function StatusBar({ torrents, onPauseAll, onResumeAll }: Props) {
  const totalDownload = torrents.reduce(
    (sum, torrent) => sum + torrent.downloadSpeed,
    0,
  );
  const totalUpload = torrents.reduce(
    (sum, torrent) => sum + torrent.uploadSpeed,
    0,
  );
  const downloading = torrents.filter((t) => t.state === "downloading").length;
  const seeding = torrents.filter((t) => t.state === "seeding").length;
  const paused = torrents.filter((t) => t.state === "paused").length;
  const canPauseAny = torrents.some((t) =>
    ["downloading", "seeding", "queued", "scheduled"].includes(t.state),
  );
  const canResumeAny = paused > 0;

  return (
    <footer className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t border-line bg-page px-8 py-2.5 text-sm">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 opacity-80">
        <span className="inline-flex items-center gap-1 font-medium text-accent">
          <ArrowDownIcon size={15} weight="bold" />
          {formatBytes(totalDownload)}/s
        </span>
        <span className="inline-flex items-center gap-1 font-medium text-seeding">
          <ArrowUpIcon size={15} weight="bold" />
          {formatBytes(totalUpload)}/s
        </span>
        <span className="opacity-75">
          {torrents.length} {torrents.length === 1 ? "torrent" : "torrents"}
          {downloading > 0 && ` · ${downloading} downloading`}
          {seeding > 0 && ` · ${seeding} seeding`}
          {paused > 0 && ` · ${paused} paused`}
        </span>
      </div>
      <div className="flex items-center gap-2">
        <Button
          className="px-2.5 py-1 text-xs"
          onClick={onPauseAll}
          disabled={!canPauseAny}
        >
          <PauseIcon size={14} />
          Pause all
        </Button>
        <Button
          className="px-2.5 py-1 text-xs"
          onClick={onResumeAll}
          disabled={!canResumeAny}
        >
          <PlayIcon size={14} />
          Resume all
        </Button>
      </div>
    </footer>
  );
}

export default StatusBar;
