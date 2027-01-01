-- The magnet link of a torrent whose files are not known yet. Its torrent_file is empty until then.
ALTER TABLE torrents ADD COLUMN link TEXT;
-- False until it is loaded for the first time, when files that were already there could be overwritten.
ALTER TABLE torrents ADD COLUMN started INTEGER NOT NULL DEFAULT 1;
