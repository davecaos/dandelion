import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  addTorrent,
  listTorrents,
  pauseTorrent,
  removeTorrent,
  resumeTorrent,
} from "./api";
import type { Torrent } from "./api";
import TorrentRow from "./TorrentRow";
import "./App.css";

const REFRESH_INTERVAL_MS = 1000;

function fileName(path: string) {
  return path.split(/[\\/]/).pop();
}

function App() {
  const [torrents, setTorrents] = useState<Torrent[]>([]);
  const [error, setError] = useState<string | null>(null);

  async function refresh() {
    try {
      setTorrents(await listTorrents());
    } catch (cause) {
      setError(String(cause));
    }
  }

  useEffect(() => {
    refresh();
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

  return (
    <main className="container">
      <header className="toolbar">
        <h1>Torrents</h1>
        <button onClick={() => run(chooseTorrents)}>Add torrent</button>
      </header>
      {error !== null && (
        <div className="error" role="alert">
          <span>{error}</span>
          <button onClick={() => setError(null)}>Dismiss</button>
        </div>
      )}
      {torrents.length === 0 ? (
        <p className="empty">
          No torrents yet. Add a .torrent file to start downloading.
        </p>
      ) : (
        <ul className="torrents">
          {torrents.map((torrent) => (
            <TorrentRow
              key={torrent.infoHash}
              torrent={torrent}
              onPause={() => run(() => pauseTorrent(torrent.infoHash))}
              onResume={() => run(() => resumeTorrent(torrent.infoHash))}
              onRemove={() => run(() => removeTorrent(torrent.infoHash))}
            />
          ))}
        </ul>
      )}
    </main>
  );
}

export default App;
