-- Rewind a run to step N (FG-04): the workspace files go back to how they
-- were after step N, the transcript is cut at the same step, and the run can
-- continue from there. Nothing is thrown away: the cut-off part of the run is
-- kept here as an archived branch.

-- One row per rewind. `archived` is JSON (aai-runtime `RewindArchive`): the
-- cut-off messages with their sequence numbers and times, the tool execution
-- records of the cut-off calls, and the run state before the rewind.
CREATE TABLE run_rewinds (
    id           TEXT PRIMARY KEY NOT NULL,
    run_id       TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    -- The run continues after this step (0 = from the start).
    to_step      INTEGER NOT NULL CHECK (to_step >= 0),
    -- Steps the run had taken when it was rewound.
    from_step    INTEGER NOT NULL,
    -- First transcript sequence number that was cut off.
    cut_from_seq INTEGER NOT NULL,
    -- The owner's new instruction for the continued run, if any.
    instruction  TEXT,
    -- Who rewound it (a verified person; see the audit trail entry run.rewind).
    requested_by TEXT NOT NULL,
    archived     TEXT NOT NULL,
    at           TEXT NOT NULL
);
CREATE INDEX idx_run_rewinds_run ON run_rewinds(run_id, at);

-- Per-step file states for aai-undo: what a run's file held after the write
-- calls of one step. `undo_files` keeps only the state before the run and the
-- state at its end; these rows say what it was in between. A row is written
-- (unrecorded) when a write of that step is snapshotted and filled in after
-- the write. Rows of steps a rewind cut off are kept, marked `archived_by`.
CREATE TABLE undo_versions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      TEXT NOT NULL REFERENCES undo_runs(run_id) ON DELETE CASCADE,
    path        TEXT NOT NULL,
    step        INTEGER NOT NULL CHECK (step >= 0),
    after_state TEXT NOT NULL DEFAULT 'unrecorded'
        CHECK (after_state IN ('unrecorded', 'absent', 'present')),
    after_hash  TEXT,
    at          TEXT NOT NULL,
    -- The run_rewinds id that cut this step off; NULL while it is current.
    archived_by TEXT
);
CREATE UNIQUE INDEX idx_undo_versions_live
    ON undo_versions(run_id, path, step) WHERE archived_by IS NULL;
CREATE INDEX idx_undo_versions_run ON undo_versions(run_id, step);
CREATE INDEX idx_undo_versions_hash ON undo_versions(after_hash);
