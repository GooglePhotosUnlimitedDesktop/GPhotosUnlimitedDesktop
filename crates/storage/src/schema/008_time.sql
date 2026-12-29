-- How long a transfer worked, without its time in the queue.
ALTER TABLE transfers ADD COLUMN began_at INTEGER;
ALTER TABLE transfers ADD COLUMN worked_ms INTEGER NOT NULL DEFAULT 0;
CREATE TRIGGER transfers_begin AFTER UPDATE OF state ON transfers
    WHEN NEW.state = 'running' AND OLD.state <> 'running'
BEGIN
    UPDATE transfers SET began_at = NEW.updated_at WHERE id = NEW.id;
END;
CREATE TRIGGER transfers_end AFTER UPDATE OF state ON transfers
    WHEN NEW.state <> 'running' AND OLD.state = 'running' AND NEW.began_at IS NOT NULL
BEGIN
    UPDATE transfers SET worked_ms = worked_ms + MAX(0, NEW.updated_at - NEW.began_at), began_at = NULL WHERE id = NEW.id;
END;
-- Adds up a long queue without reading its rows.
CREATE INDEX transfers_load ON transfers(state, kind, size, account_id);
