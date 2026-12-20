-- Overlap notices of parallel tasks (FG-10, aai-tasks `overlap::notices`).
--
-- What the board shows about overlapping work: a task held or warned at
-- start because it shares files with work under way, and file writes that
-- were held, warned or refused because another task holds the file. Used to
-- live in memory only, so after a restart the board lost them and a task
-- held behind another was not started when that one ended. Like the leases
-- (0073) this is coordination, not a security boundary.
--
-- One row per (task, other task, kind): a newer notice of the same kind
-- replaces the older one. Rows go when either task ends (released by the
-- app) or is deleted (cascade).
CREATE TABLE work_overlap_notices (
    task_id       TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    other_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN
                      ('held', 'warned', 'write_held', 'write_warned', 'delete_refused')),
    other_title   TEXT NOT NULL,
    -- JSON arrays of repository-relative paths.
    files         TEXT NOT NULL,
    modules       TEXT NOT NULL,
    reason        TEXT NOT NULL,
    at            TEXT NOT NULL,
    PRIMARY KEY (task_id, other_task_id, kind)
);

CREATE INDEX work_overlap_notices_company ON work_overlap_notices (company_id);
CREATE INDEX work_overlap_notices_other ON work_overlap_notices (other_task_id, kind);
