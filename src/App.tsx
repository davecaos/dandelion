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

function App() {
  const [torrents, setTorrents] = useState<Torrent[]>([]);

  async function refresh() {
    setTorrents(await listTorrents());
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
    await Promise.all(paths.map(addTorrent));
    await refresh();
  }

  async function run(action: Promise<void>) {
    await action;
    await refresh();
  }

  return (
    <main className="container">
      <header className="toolbar">
        <h1>Torrents</h1>
        <button onClick={chooseTorrents}>Add torrent</button>
      </header>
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
              onPause={() => run(pauseTorrent(torrent.infoHash))}
              onResume={() => run(resumeTorrent(torrent.infoHash))}
              onRemove={() => run(removeTorrent(torrent.infoHash))}
            />
          ))}
        </ul>
      )}
    </main>
  );
}

export default App;
