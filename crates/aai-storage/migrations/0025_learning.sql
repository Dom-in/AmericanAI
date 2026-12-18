-- Learning from reviewed work (crate aai-memory, lessons).
--
-- A lesson is a memory of kind 'lesson' in an employee's scope (0008
-- `memories`). This table records every review that taught it: which task,
-- who reviewed, what kind of signal (sent back, accepted, repeated failure),
-- the reviewer's words and when. The number of rows of a lesson is how many
-- times it was learned; near-identical lessons are merged into one memory and
-- gain a row instead of a second memory. Rows go with their lesson (cascade),
-- so deleting a lesson erases its provenance too.

CREATE TABLE memory_lesson_occurrences (
    seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_id     TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    employee_id   TEXT NOT NULL,
    signal        TEXT NOT NULL,     -- sent_back | accepted | repeated_failure
    task_id       TEXT,
    -- The reviewed decision (the task's status-history sequence number), so
    -- recording the same review twice is a no-op.
    decision_ref  TEXT,
    reviewer      TEXT NOT NULL,     -- JSON: {"kind":"owner"} | {"kind":"system"} | {"kind":"employee","id":"..."}
    note          TEXT,              -- the reviewer's words, when there were any
    recorded_at   TEXT NOT NULL
);
CREATE INDEX idx_lesson_occurrences_memory ON memory_lesson_occurrences(memory_id);
CREATE INDEX idx_lesson_occurrences_employee ON memory_lesson_occurrences(employee_id, recorded_at);
CREATE UNIQUE INDEX idx_lesson_occurrences_decision
    ON memory_lesson_occurrences(employee_id, task_id, decision_ref, signal)
    WHERE decision_ref IS NOT NULL;

-- Per-employee switch. No row means learning is on (the default).
CREATE TABLE employee_learning_settings (
    employee_id  TEXT PRIMARY KEY,
    enabled      INTEGER NOT NULL,
    updated_at   TEXT NOT NULL,
    updated_by   TEXT NOT NULL
);

-- Same defensive cleanup as 0024: the setting goes with its employee. (The
-- employee's lessons are memories in its scope, removed by 0024's trigger;
-- their occurrences follow by cascade.)
CREATE TRIGGER employees_cleanup_learning BEFORE DELETE ON employees
BEGIN
    DELETE FROM employee_learning_settings WHERE employee_id = OLD.id;
END;
