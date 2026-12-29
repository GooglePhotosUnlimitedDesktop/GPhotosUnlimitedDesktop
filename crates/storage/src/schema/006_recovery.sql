-- The review finds what needs the user first, also in a queue of many thousands.
CREATE INDEX recovery_by_state ON recovery_items(account_id, state, updated_at);
