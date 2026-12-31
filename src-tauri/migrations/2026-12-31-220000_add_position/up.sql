ALTER TABLE torrents ADD COLUMN position INTEGER NOT NULL DEFAULT 0;

UPDATE torrents SET position = (
    SELECT COUNT(*) FROM torrents AS earlier
    WHERE (earlier.added_at, earlier.rowid) < (torrents.added_at, torrents.rowid)
);
