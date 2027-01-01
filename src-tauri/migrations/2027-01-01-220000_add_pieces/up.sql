-- Which pieces of a torrent are on disk, one bit for each, and what its files were like when that
-- was saved. Both are NULL when the files have to be checked.
ALTER TABLE torrents ADD COLUMN pieces BLOB;
ALTER TABLE torrents ADD COLUMN file_stamps TEXT;
-- Whether it uses files that were there before it. The first versions did not remember it.
ALTER TABLE torrents ADD COLUMN reused INTEGER NOT NULL DEFAULT 1;
