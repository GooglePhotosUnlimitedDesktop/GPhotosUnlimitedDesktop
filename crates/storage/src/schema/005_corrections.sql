-- Album entries name their album by its key. The number that was stored
-- instead matched none of them.
UPDATE albums SET collection_id = album_key;

-- The service gives the offset of the time zone in milliseconds. It was
-- stored as seconds, which moved every date by months.
UPDATE media SET extra = json_set(extra, '$.tz', json_extract(extra, '$.tz') / 1000)
    WHERE json_extract(extra, '$.tz') <> 0;

-- Everything the storage report and the recovery scan compare, so that they
-- never read the rows themselves.
DROP INDEX media_quota;
CREATE INDEX media_quota ON media(account_id, quota, dedup_key, media_key) WHERE canonical = 1;
CREATE INDEX media_entries ON media(account_id, dedup_key, trashed_at, collection_id) WHERE canonical = 0;
