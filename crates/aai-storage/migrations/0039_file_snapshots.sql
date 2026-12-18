-- Undo of employee file changes (crate aai-undo).
--
-- Before an employee's run first writes a file, the file's prior content (or
-- the fact that it did not exist) is stored in a content-addressed snapshot
-- store on disk; these tables say which run touched which file, what it
-- looked like before and what the run left behind, and which restores the
-- owner performed. Blob bytes live on disk under the app-data folder; the
-- `undo_blobs` rows track their size for the retention cap.
--
-- run_id / employee_id are plain ids without foreign keys to other
-- subsystems: a snapshot must outlive a deleted run or employee record.

CREATE TABLE undo_runs (
    run_id      TEXT PRIMARY KEY,
    employee_id TEXT NOT NULL,
    -- 1 = the owner chose to keep this run's snapshots; retention skips it.
    kept        INTEGER NOT NULL DEFAULT 0 CHECK (kept IN (0, 1)),
    created_at  TEXT NOT NULL
);
CREATE INDEX idx_undo_runs_prune ON undo_runs(kept, created_at);

CREATE TABLE undo_blobs (
    hash       TEXT PRIMARY KEY,
    size       INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE undo_files (
    run_id      TEXT NOT NULL REFERENCES undo_runs(run_id) ON DELETE CASCADE,
    -- Canonical absolute path, and the allowed root it lies in.
    path        TEXT NOT NULL,
    root        TEXT NOT NULL,
    -- Path relative to the root, '/'-separated, for display.
    rel_path    TEXT NOT NULL,
    -- NULL: the file did not exist before the run.
    before_hash TEXT,
    after_state TEXT NOT NULL DEFAULT 'unrecorded'
        CHECK (after_state IN ('unrecorded', 'absent', 'present')),
    after_hash  TEXT,
    captured_at TEXT NOT NULL,
    restored_at TEXT,
    PRIMARY KEY (run_id, path)
);
CREATE INDEX idx_undo_files_before ON undo_files(before_hash);
CREATE INDEX idx_undo_files_after ON undo_files(after_hash);

CREATE TABLE undo_restores (
    id            TEXT PRIMARY KEY,
    run_id        TEXT NOT NULL REFERENCES undo_runs(run_id) ON DELETE CASCADE,
    path          TEXT NOT NULL,
    -- restored | removed | already_restored | conflict | failed
    outcome       TEXT NOT NULL,
    detail        TEXT NOT NULL DEFAULT '',
    forced        INTEGER NOT NULL CHECK (forced IN (0, 1)),
    -- Content that the restore overwrote (kept so it can be recovered).
    replaced_hash TEXT,
    actor_kind    TEXT NOT NULL,
    actor_id      TEXT,
    session_id    TEXT,
    at            TEXT NOT NULL
);
CREATE INDEX idx_undo_restores_run ON undo_restores(run_id, at);
CREATE INDEX idx_undo_restores_replaced ON undo_restores(replaced_hash);
