import { useEffect, useState } from "react";
import {
  FileArrowDownIcon,
  PlusIcon,
  WarningCircleIcon,
  XIcon,
} from "@phosphor-icons/react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  addTorrent,
  listTorrents,
  pauseTorrent,
  removeTorrent,
  resumeTorrent,
  revealTorrent,
  torrentOptions,
  updateTorrentSettings,
} from "./api";
import type { Torrent, TorrentOptions } from "./api";
import Dialog from "./components/Dialog";
import Header from "./components/Header";
import RemoveForm from "./ui/RemoveForm";
import SettingsForm from "./ui/SettingsForm";
import Splash from "./ui/Splash";
import TorrentList from "./ui/TorrentList";
import dandelionIcon from "./assets/dandelion.svg";
import "./App.css";

const REFRESH_INTERVAL_MS = 1000;
const SPLASH_MIN_MS = 3000;

function fileName(path: string) {
  return path.split(/[\\/]/).pop();
}

function App() {
  const [torrents, setTorrents] = useState<Torrent[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [editing, setEditing] = useState<{
    torrent: Torrent;
    options: TorrentOptions;
  } | null>(null);
  const [removing, setRemoving] = useState<Torrent | null>(null);

  async function refresh() {
    try {
      setTorrents(await listTorrents());
    } catch (cause) {
      setError(String(cause));
    }
  }

  useEffect(() => {
    const splashTime = new Promise((resolve) =>
      setTimeout(resolve, SPLASH_MIN_MS),
    );
    Promise.all([refresh(), splashTime]).then(() => setReady(true));
    const timer = setInterval(refresh, REFRESH_INTERVAL_MS);
    return () => clearInterval(timer);
  }, []);

  async function chooseTorrents() {
    const paths = await open({
      multiple: true,
      filters: [{ name: "Torrent", extensions: ["torrent"] }],
    });
    if (paths === null) {
      return;
    }
    const results = await Promise.allSettled(paths.map(addTorrent));
    const failures = results.flatMap((result, index) =>
      result.status === "rejected"
        ? [`${fileName(paths[index])}: ${result.reason}`]
        : [],
    );
    if (failures.length > 0) {
      setError(failures.join("\n"));
    }
  }

  async function run(action: () => Promise<void>) {
    setError(null);
    try {
      await action();
    } catch (cause) {
      setError(String(cause));
    }
    await refresh();
  }

  async function openSettings(torrent: Torrent) {
    setEditing({ torrent, options: await torrentOptions(torrent.infoHash) });
  }

  if (!ready) {
    return <Splash />;
  }

  return (
    <div className="flex h-screen flex-col">
      <Header
        icon={<img src={dandelionIcon} alt="" width={40} height={40} />}
        title="Dandelion"
        actions={
          <button
            className="p-2"
            onClick={() => run(chooseTorrents)}
            title="Add torrent"
            aria-label="Add torrent"
          >
            <PlusIcon size={20} weight="bold" />
          </button>
        }
      />
      {error !== null && (
        <div
          className="mx-8 mt-4 flex items-start gap-2 rounded-lg border border-danger px-3 py-2.5 wrap-anywhere whitespace-pre-line text-danger"
          role="alert"
        >
          <WarningCircleIcon className="shrink-0" size={24} />
          <span className="max-h-32 overflow-y-auto">{error}</span>
          <button
            className="ml-auto shrink-0 px-3 py-1 text-sm"
            onClick={() => setError(null)}
          >
            <XIcon />
            Dismiss
          </button>
        </div>
      )}
      <main className="flex-1 overflow-y-auto px-8 py-4">
        {torrents.length === 0 ? (
          <div className="mt-16 text-center opacity-70">
            <FileArrowDownIcon className="mx-auto" size={48} />
            <p className="mt-4">
              No torrents yet. Add a .torrent file to start downloading.
            </p>
          </div>
        ) : (
          <TorrentList
            torrents={torrents}
            onReveal={({ infoHash }) => run(() => revealTorrent(infoHash))}
            onPause={({ infoHash }) => run(() => pauseTorrent(infoHash))}
            onResume={({ infoHash }) => run(() => resumeTorrent(infoHash))}
            onRemove={setRemoving}
            onSettings={(torrent) => run(() => openSettings(torrent))}
          />
        )}
      </main>
      {removing !== null && (
        <Dialog
          title="Remove torrent"
          subtitle={removing.name}
          onClose={() => setRemoving(null)}
        >
          <RemoveForm
            onCancel={() => setRemoving(null)}
            onRemove={(deleteFiles) => {
              setRemoving(null);
              run(() => removeTorrent(removing.infoHash, deleteFiles));
            }}
          />
        </Dialog>
      )}
      {editing !== null && (
        <Dialog
          title="Settings"
          subtitle={editing.torrent.name}
          onClose={() => setEditing(null)}
        >
          <SettingsForm
            options={editing.options}
            onCancel={() => setEditing(null)}
            onSave={(settings) => {
              setEditing(null);
              run(() =>
                updateTorrentSettings(editing.torrent.infoHash, settings),
              );
            }}
          />
        </Dialog>
      )}
    </div>
  );
}

export default App;
