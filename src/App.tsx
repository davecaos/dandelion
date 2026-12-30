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
import SettingsForm from "./SettingsForm";
import Splash from "./Splash";
import TorrentList from "./TorrentList";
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
    <main className="container">
      <header className="toolbar">
        <h1>
          <img src={dandelionIcon} alt="" width={40} height={40} />
          Dandelion
        </h1>
        <button
          className="icon-button"
          onClick={() => run(chooseTorrents)}
          title="Add torrent"
          aria-label="Add torrent"
        >
          <PlusIcon size={20} weight="bold" />
        </button>
      </header>
      {error !== null && (
        <div className="error" role="alert">
          <WarningCircleIcon size={24} />
          <span>{error}</span>
          <button onClick={() => setError(null)}>
            <XIcon />
            Dismiss
          </button>
        </div>
      )}
      {torrents.length === 0 ? (
        <div className="empty">
          <FileArrowDownIcon size={48} />
          <p>No torrents yet. Add a .torrent file to start downloading.</p>
        </div>
      ) : (
        <TorrentList
          torrents={torrents}
          onReveal={({ infoHash }) => run(() => revealTorrent(infoHash))}
          onPause={({ infoHash }) => run(() => pauseTorrent(infoHash))}
          onResume={({ infoHash }) => run(() => resumeTorrent(infoHash))}
          onRemove={({ infoHash }) => run(() => removeTorrent(infoHash))}
          onSettings={(torrent) => run(() => openSettings(torrent))}
        />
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
    </main>
  );
}

export default App;
