-- Torrents without a folder are in the Downloads folder of the system, the only one there was.
ALTER TABLE torrents ADD COLUMN folder TEXT;
