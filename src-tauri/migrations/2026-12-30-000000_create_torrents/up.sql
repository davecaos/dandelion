-- Databases made before the app had migrations already have these tables.
CREATE TABLE IF NOT EXISTS torrents (
    info_hash TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    torrent_file BLOB NOT NULL,
    total_bytes INTEGER NOT NULL,
    paused INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE IF NOT EXISTS torrent_settings (
    info_hash TEXT PRIMARY KEY NOT NULL
        REFERENCES torrents (info_hash) ON DELETE CASCADE,
    settings TEXT NOT NULL
);
