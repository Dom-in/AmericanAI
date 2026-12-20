-- The file library: which files each employee run created or changed.
--
-- `undo_files` (0039) already records every file an employee's file tool
-- writes, but its rows go when the undo copies expire. This table keeps the
-- path only, so the library still lists a file after that. It never holds
-- file content.
--
-- Triggers fill it, so each recorded write is indexed in the same
-- transaction, whoever made it. They are written so they cannot fail a
-- write: OR IGNORE, and no foreign keys (like 0039, ids are plain).

CREATE TABLE produced_files (
    -- Handed to the app instead of a path; grows with the first write.
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The run's company. Every read is limited to one company.
    company_id  TEXT NOT NULL,
    run_id      TEXT NOT NULL,
    employee_id TEXT NOT NULL,
    task_id     TEXT,
    -- Relative to the company's folder, '/'-separated.
    path        TEXT NOT NULL,
    -- 1: the file did not exist before this run.
    created     INTEGER NOT NULL CHECK (created IN (0, 1)),
    -- pending: about to be written, result not recorded yet.
    -- present: the run left the file there, new or changed.
    -- gone:    the run deleted it or moved it away.
    -- undone:  same as before the run (put back, or never changed).
    state       TEXT NOT NULL CHECK (state IN ('pending', 'present', 'gone', 'undone')),
    -- When the run first touched the file.
    at          TEXT NOT NULL,
    UNIQUE (run_id, path)
);
CREATE INDEX idx_produced_files_company ON produced_files(company_id, id DESC);
CREATE INDEX idx_produced_files_path ON produced_files(company_id, path, id);

-- What is already recorded. Only files inside the run's own company folder
-- are taken: `rel_path` starts with the company id there.
INSERT OR IGNORE INTO produced_files (company_id, run_id, employee_id, task_id, path, created, state, at)
SELECT r.company_id, f.run_id, r.employee_id, r.task_id,
       substr(f.rel_path, length(r.company_id) + 2),
       f.before_hash IS NULL,
       CASE WHEN f.after_state = 'unrecorded' THEN 'pending'
            WHEN f.restored_at IS NOT NULL OR f.after_hash IS f.before_hash THEN 'undone'
            WHEN f.after_state = 'absent' THEN 'gone'
            ELSE 'present' END,
       f.captured_at
FROM undo_files f JOIN agent_runs r ON r.id = f.run_id
WHERE r.company_id IS NOT NULL
  AND substr(f.rel_path, 1, length(r.company_id) + 1) = r.company_id || '/'
ORDER BY f.captured_at, f.rowid;

CREATE TRIGGER produced_files_capture AFTER INSERT ON undo_files
BEGIN
    INSERT OR IGNORE INTO produced_files (company_id, run_id, employee_id, task_id, path, created, state, at)
    SELECT r.company_id, NEW.run_id, r.employee_id, r.task_id,
           substr(NEW.rel_path, length(r.company_id) + 2),
           NEW.before_hash IS NULL, 'pending', NEW.captured_at
    FROM agent_runs r
    WHERE r.id = NEW.run_id
      AND r.company_id IS NOT NULL
      AND substr(NEW.rel_path, 1, length(r.company_id) + 1) = r.company_id || '/';
END;

-- The run's result, again after a rewind (the rewound content is recorded).
CREATE TRIGGER produced_files_result AFTER UPDATE OF after_state, after_hash ON undo_files
WHEN NEW.after_state <> 'unrecorded'
BEGIN
    UPDATE produced_files
    SET state = CASE WHEN NEW.after_hash IS NEW.before_hash THEN 'undone'
                     WHEN NEW.after_state = 'absent' THEN 'gone'
                     ELSE 'present' END
    WHERE run_id = NEW.run_id
      AND company_id || '/' || path = NEW.rel_path;
END;

-- The owner put the file back as it was before the run.
CREATE TRIGGER produced_files_restored AFTER UPDATE OF restored_at ON undo_files
WHEN NEW.restored_at IS NOT NULL
BEGIN
    UPDATE produced_files SET state = 'undone'
    WHERE run_id = NEW.run_id
      AND company_id || '/' || path = NEW.rel_path;
END;

-- A deleted company takes its entries with it.
CREATE TRIGGER companies_cleanup_produced_files AFTER DELETE ON companies
BEGIN
    DELETE FROM produced_files WHERE company_id = OLD.id;
END;
