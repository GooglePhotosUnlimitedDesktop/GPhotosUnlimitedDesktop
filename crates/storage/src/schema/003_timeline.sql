-- Holds every column the library's usual filters read, in the order it shows,
-- so that jumping far into a large library does not read the rows it skips.
DROP INDEX media_timeline;
CREATE INDEX media_timeline
    ON media(account_id, canonical, trashed_at, taken_at DESC, media_key, locked, archived, favorite, kind, quota);
