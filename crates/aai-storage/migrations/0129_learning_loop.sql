-- The learning loop (aai-workforce src/improve): what went wrong, the likely
-- cause, what was learned from it, which later work was given the lesson and
-- whether that work went better.
--
-- Nothing here is read for permissions, approvals, budgets, credentials or
-- the choice of a model. All of it is recorded facts and the owner's
-- decisions; no text from a task's result, a web page or a repository is
-- stored in it.

-- When failures began to be recorded. Older work, and work from before an
-- employee's learning was last switched on, has no recorded failures; that it
-- went well is not known, so it is never counted as if it had.
CREATE TABLE learning_started (at TEXT NOT NULL);
INSERT INTO learning_started (at) VALUES (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now'));

-- Something learned. While it is in use, its text is the employee's lesson
-- in `memories` (`memory_id`) and nowhere else. Out of use, the memory is
-- deleted, so no run and no memory search can find it, and the text waits in
-- `kept_*` for an undo.
CREATE TABLE learned_items (
    id            TEXT PRIMARY KEY NOT NULL,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id   TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    -- lesson: given to the employee's later work.
    -- advice: something only the owner can do; never applied by the app.
    kind          TEXT NOT NULL CHECK (kind IN ('lesson', 'advice')),
    -- Which rule or review it came from: sent_back, accepted,
    -- repeated_failure, or a failure rule (step_limit, tool_failing, ...).
    rule          TEXT NOT NULL,
    tool          TEXT,
    -- What makes a later problem "the same problem". NULL: not measured.
    signature     TEXT,
    -- The kind of work it is about; later tasks of this kind are compared.
    work_kind     TEXT NOT NULL,
    task_id       TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    -- A colleague's lesson the owner passed on: the lesson it was copied from.
    shared_from   TEXT REFERENCES learned_items(id) ON DELETE SET NULL,
    -- trying | kept | retired (did not help, or made room) | forgotten
    state         TEXT NOT NULL CHECK (state IN ('trying', 'kept', 'retired', 'forgotten')),
    -- owner | system: who put it in this state. The app never changes what
    -- the owner decided.
    decided_by    TEXT NOT NULL CHECK (decided_by IN ('owner', 'system')),
    edited        INTEGER NOT NULL DEFAULT 0,
    memory_id     TEXT UNIQUE,
    kept_title    TEXT,
    kept_text     TEXT,
    created_at    TEXT NOT NULL,
    -- Later work counts from here (moves when it is put back in use).
    in_use_since  TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX idx_learned_company ON learned_items(company_id, created_at);
CREATE INDEX idx_learned_employee ON learned_items(employee_id, signature);
CREATE INDEX idx_learned_task ON learned_items(task_id);

-- Deleting the memory (the owner's memory editor, "forget everything") is a
-- real erasure: what was learned and its history go with it. The app clears
-- memory_id first when it only takes a lesson out of use.
CREATE TRIGGER memories_cleanup_learned AFTER DELETE ON memories
WHEN OLD.kind = 'lesson'
BEGIN
    DELETE FROM learned_items WHERE memory_id = OLD.id;
END;

-- The owner can also correct a lesson in the employee's memory. Its words are
-- then the owner's, not the app's.
CREATE TRIGGER memories_edit_learned AFTER UPDATE OF content ON memories
WHEN OLD.kind = 'lesson' AND NEW.content <> OLD.content
BEGIN
    UPDATE learned_items SET edited = 1 WHERE memory_id = OLD.id;
END;

-- Work that did not go well, with the likely cause worked out by fixed rules
-- from recorded facts. One row per recorded decision.
CREATE TABLE work_failures (
    id            TEXT PRIMARY KEY NOT NULL,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id   TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    task_id       TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    run_id        TEXT,
    decision_ref  TEXT NOT NULL,     -- the task's status-history sequence number
    rule          TEXT NOT NULL,
    -- model | instruction | tool | environment | planning | unknown
    cause         TEXT NOT NULL,
    signature     TEXT NOT NULL,
    facts         TEXT NOT NULL,     -- JSON counts the cause was worked out from
    learned_id    TEXT REFERENCES learned_items(id) ON DELETE SET NULL,
    at            TEXT NOT NULL,
    UNIQUE (task_id, decision_ref)
);
CREATE INDEX idx_work_failures_company ON work_failures(company_id, at);
CREATE INDEX idx_work_failures_employee ON work_failures(employee_id, at);

-- Which runs were given which lesson.
CREATE TABLE learned_uses (
    learned_id    TEXT NOT NULL REFERENCES learned_items(id) ON DELETE CASCADE,
    run_id        TEXT NOT NULL,
    task_id       TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    at            TEXT NOT NULL,
    PRIMARY KEY (learned_id, run_id)
);
CREATE INDEX idx_learned_uses_task ON learned_uses(task_id);

-- The improvement history. `detail` holds the numbers a decision was based
-- on, and the earlier text or state an undo goes back to.
CREATE TABLE learned_events (
    seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    learned_id    TEXT NOT NULL REFERENCES learned_items(id) ON DELETE CASCADE,
    at            TEXT NOT NULL,
    actor         TEXT NOT NULL CHECK (actor IN ('owner', 'system')),
    action        TEXT NOT NULL,
    detail        TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX idx_learned_events_item ON learned_events(learned_id, seq);

-- Work a company does again and again, and the skill proposal made for it.
-- One row per kind of repeated work, so the owner is asked once.
CREATE TABLE repeated_work (
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    -- The kind of work and the words of the task title, without numbers.
    work_key      TEXT NOT NULL,
    -- Tasks of this kind when it was noticed.
    times         INTEGER NOT NULL,
    task_id       TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    -- NULL while the draft is being made.
    proposal_id   TEXT REFERENCES skill_proposals(id) ON DELETE CASCADE,
    at            TEXT NOT NULL,
    PRIMARY KEY (company_id, work_key)
);
CREATE INDEX idx_learned_shared ON learned_items(shared_from);
