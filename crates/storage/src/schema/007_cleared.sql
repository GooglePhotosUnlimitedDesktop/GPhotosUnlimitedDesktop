-- Cleared from the list by the user. The record stays: the watchdog still
-- needs to know which copies must not cost storage.
ALTER TABLE recovery_items ADD COLUMN cleared INTEGER NOT NULL DEFAULT 0;
DROP INDEX recovery_by_state;
CREATE INDEX recovery_by_state ON recovery_items(account_id, cleared, state, updated_at);
