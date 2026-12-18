-- Backup, restore and export (crate: aai-backup).
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by
-- Rust types. Nothing here is a secret and no passphrase is ever stored.
-- Schedule and retention settings live in `settings` under `backup.schedule`.

-- One row per finished backup attempt (completed, failed or cancelled). Rows
-- are written after the attempt ends, so a backup never contains a record of
-- itself "in progress".
CREATE TABLE backup_history (
    id              TEXT PRIMARY KEY NOT NULL,   -- backup id, identical to the archive manifest's
    kind            TEXT NOT NULL,               -- manual | scheduled | safety | pre_migration
    status          TEXT NOT NULL,               -- completed | failed | cancelled
    path            TEXT,                        -- archive path at creation time; NULL when none was produced
    size_bytes      INTEGER,
    archive_sha256  TEXT,
    encrypted       INTEGER NOT NULL DEFAULT 0,
    verified_at     TEXT,                        -- when the finished archive passed a full verify
    started_at      TEXT NOT NULL,
    finished_at     TEXT NOT NULL,
    error           TEXT,
    summary         TEXT NOT NULL DEFAULT '{}',  -- JSON: counts, totals, warnings
    pruned_at       TEXT                         -- when retention deleted the archive file
);
CREATE INDEX idx_backup_history_finished ON backup_history(finished_at DESC);
CREATE INDEX idx_backup_history_kind ON backup_history(kind, status, finished_at DESC);

-- Durable log of backup / restore / prune / export activity. Append-only.
CREATE TABLE backup_log (
    seq      INTEGER PRIMARY KEY AUTOINCREMENT,
    id       TEXT NOT NULL UNIQUE,
    at       TEXT NOT NULL,
    kind     TEXT NOT NULL,                      -- backup_started | backup_completed | backup_failed | restore_staged | restore_applied | prune_completed | ...
    summary  TEXT NOT NULL,
    payload  TEXT NOT NULL DEFAULT 'null'        -- JSON
);
CREATE INDEX idx_backup_log_at ON backup_log(at DESC);
