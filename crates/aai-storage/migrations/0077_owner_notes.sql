-- Owner notes: steer a running employee without stopping it (aai-runtime
-- store/notes.rs). A signed-in owner sends a note to a run in progress; the
-- engine reads it at the run's next step boundary (between model calls,
-- never during a tool call) and puts it in the transcript as an owner
-- message. A note sent while the task has no run working waits for the next
-- run of that task. A note is guidance only: it never changes grants,
-- budgets, approvals or the plan gate (those are checked outside the model).
-- Every note is also in the audit trail (`run.note`).
CREATE TABLE owner_notes (
    id               TEXT PRIMARY KEY NOT NULL,
    -- The task whose runs the note is for. Any run of the task may take it.
    task_id          TEXT,
    -- The run it was sent to, if one was named. A note without a task is
    -- for this run only.
    run_id           TEXT REFERENCES agent_runs(id) ON DELETE CASCADE,
    body             TEXT NOT NULL,
    -- Who sent it (a verified person; see the audit entry run.note).
    sent_by          TEXT NOT NULL,
    -- desk | phone
    channel          TEXT NOT NULL DEFAULT 'desk',
    sent_at          TEXT NOT NULL,
    status           TEXT NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued', 'delivered')),
    -- Where it was read: run, step (model turns before it) and transcript seq.
    delivered_run_id TEXT,
    delivered_step   INTEGER,
    delivered_seq    INTEGER,
    delivered_at     TEXT,
    CHECK (task_id IS NOT NULL OR run_id IS NOT NULL)
);
CREATE INDEX idx_owner_notes_task ON owner_notes(task_id, status, sent_at);
CREATE INDEX idx_owner_notes_run ON owner_notes(run_id, status, sent_at);
CREATE INDEX idx_owner_notes_delivered ON owner_notes(delivered_run_id, delivered_seq);
