-- The hidden folders of the torrents that were removed while their disk was not connected. They go
-- to the Trash when it is back.
CREATE TABLE leftovers (
    folder TEXT PRIMARY KEY NOT NULL
);
