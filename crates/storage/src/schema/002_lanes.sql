-- Transfers with the same lane run one after another, in the order they were
-- queued. Everything else has no lane.
ALTER TABLE transfers ADD COLUMN lane TEXT;
CREATE INDEX transfers_lane ON transfers(account_id, lane, id)
    WHERE lane IS NOT NULL AND state NOT IN ('completed', 'skipped', 'cancelled');
