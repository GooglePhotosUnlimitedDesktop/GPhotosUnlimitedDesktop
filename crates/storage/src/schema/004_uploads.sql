-- The same as media_timeline, for the library with the last uploads first.
CREATE INDEX media_uploads
    ON media(account_id, canonical, trashed_at, uploaded_at DESC, media_key, locked, archived, favorite, kind, quota);
