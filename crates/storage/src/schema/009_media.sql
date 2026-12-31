-- Finds the other recoveries of an item.
CREATE INDEX recovery_by_media ON recovery_items(account_id, media_key, state);
