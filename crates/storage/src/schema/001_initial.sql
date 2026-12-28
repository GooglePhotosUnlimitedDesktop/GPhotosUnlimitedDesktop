CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE profiles (
    id            TEXT PRIMARY KEY,
    email         TEXT NOT NULL,
    display_name  TEXT NOT NULL,
    avatar_color  INTEGER NOT NULL,
    is_default    INTEGER NOT NULL DEFAULT 0,
    needs_sign_in INTEGER NOT NULL DEFAULT 0,
    settings      TEXT NOT NULL DEFAULT '{}',
    created_at    INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE sync_state (
    account_id   TEXT PRIMARY KEY REFERENCES profiles(id) ON DELETE CASCADE,
    sync_token   TEXT NOT NULL DEFAULT '',
    resume_token TEXT NOT NULL DEFAULT '',
    initialized  INTEGER NOT NULL DEFAULT 0,
    undecoded    INTEGER NOT NULL DEFAULT 0,
    synced_at    INTEGER
) WITHOUT ROWID;

CREATE TABLE media (
    account_id    TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    media_key     TEXT NOT NULL,
    dedup_key     TEXT NOT NULL,
    canonical     INTEGER NOT NULL,
    collection_id TEXT NOT NULL,
    file_name     TEXT NOT NULL,
    kind          TEXT NOT NULL,
    size          INTEGER NOT NULL,
    quota         INTEGER,          -- NULL: the server did not say
    origin        TEXT NOT NULL,
    taken_at      INTEGER NOT NULL,
    uploaded_at   INTEGER NOT NULL,
    trashed_at    INTEGER NOT NULL,
    archived      INTEGER NOT NULL,
    favorite      INTEGER NOT NULL,
    locked        INTEGER NOT NULL,
    extra         TEXT NOT NULL,
    PRIMARY KEY (account_id, media_key)
) WITHOUT ROWID;
CREATE INDEX media_timeline ON media(account_id, canonical, trashed_at, taken_at DESC);
CREATE INDEX media_dedup ON media(account_id, dedup_key);
CREATE INDEX media_quota ON media(account_id, quota) WHERE canonical = 1;
CREATE INDEX media_collection ON media(account_id, collection_id) WHERE canonical = 0;

CREATE TABLE albums (
    account_id    TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    album_key     TEXT NOT NULL,
    collection_id TEXT NOT NULL,
    title         TEXT NOT NULL,
    total_items   INTEGER NOT NULL,
    sharing       TEXT NOT NULL,
    PRIMARY KEY (account_id, album_key)
) WITHOUT ROWID;

CREATE TABLE transfers (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    batch      TEXT NOT NULL,
    kind       TEXT NOT NULL,
    name       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    payload    TEXT NOT NULL,
    state      TEXT NOT NULL,
    stage      TEXT NOT NULL DEFAULT '',
    priority   INTEGER NOT NULL DEFAULT 0,
    attempts   INTEGER NOT NULL DEFAULT 0,
    round      INTEGER NOT NULL DEFAULT 0, -- attempts made before the last manual retry
    not_before INTEGER NOT NULL DEFAULT 0,
    error      TEXT,
    media_key  TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX transfers_queue ON transfers(state, priority DESC, id);
CREATE INDEX transfers_account ON transfers(account_id, id);

-- Kept when a transfer is retried, so causes stay visible.
CREATE TABLE transfer_errors (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    transfer_id INTEGER NOT NULL REFERENCES transfers(id) ON DELETE CASCADE,
    attempt     INTEGER NOT NULL,
    code        TEXT NOT NULL,
    at          INTEGER NOT NULL
);
CREATE INDEX transfer_errors_by_transfer ON transfer_errors(transfer_id, id DESC);

CREATE TABLE validations (
    account_id TEXT PRIMARY KEY REFERENCES profiles(id) ON DELETE CASCADE,
    data       TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE recovery_items (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    media_key  TEXT NOT NULL,
    state      TEXT NOT NULL,
    data       TEXT NOT NULL,
    note       TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
-- One active recovery per item, whatever the interface asks for.
CREATE UNIQUE INDEX recovery_active ON recovery_items(account_id, media_key)
    WHERE state NOT IN ('completed', 'failed', 'needs_attention', 'cancelled');

CREATE TABLE backup_rules (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    data       TEXT NOT NULL
);

CREATE TABLE known_uploads (
    account_id  TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    sha1        TEXT NOT NULL,
    media_key   TEXT NOT NULL,
    unmetered   INTEGER NOT NULL,
    quota       INTEGER,
    checked     INTEGER NOT NULL DEFAULT 0,
    uploaded_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, path)
) WITHOUT ROWID;

CREATE TABLE history (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    event      TEXT NOT NULL,
    subject    TEXT NOT NULL,
    bytes      INTEGER NOT NULL DEFAULT 0,
    at         INTEGER NOT NULL
);
CREATE INDEX history_recent ON history(account_id, id DESC);
