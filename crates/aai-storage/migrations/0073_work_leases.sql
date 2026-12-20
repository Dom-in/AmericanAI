-- Overlap detection for parallel tasks (FG-10, aai-tasks `overlap`).
--
-- A lease says "this task's run is working on this file or module". Leases
-- are coordination, not a security boundary: they let the app warn about or
-- hold a second writer instead of letting it clobber the first one's work.
-- Every lease expires on its own (`expires_at`), so a crashed run can never
-- hold anything for good; a live run renews its leases while it works and
-- they are dropped when the run ends.
CREATE TABLE work_leases (
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    run_id      TEXT,
    scope       TEXT NOT NULL CHECK (scope IN ('file', 'module')),
    -- Repository-relative, '/'-separated.
    path        TEXT NOT NULL,
    -- 'predicted' before anything was written, 'written' once the run wrote it.
    kind        TEXT NOT NULL CHECK (kind IN ('predicted', 'written')),
    acquired_at TEXT NOT NULL,
    expires_at  TEXT NOT NULL,
    PRIMARY KEY (task_id, scope, path)
);

CREATE INDEX work_leases_company_path ON work_leases (company_id, scope, path);
CREATE INDEX work_leases_expiry ON work_leases (expires_at);
