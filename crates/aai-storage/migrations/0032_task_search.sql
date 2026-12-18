-- Task full-text index, keyed by an integer so edits and deletes are lookups.
--
-- Until now aai-tasks created `task_search` on first use with `task_id` as an
-- UNINDEXED column, so its triggers ran
--   DELETE FROM task_search WHERE task_id = old.id
-- which FTS5 can only answer by reading every row of the index: each title or
-- description edit and each task delete scanned the whole table.
--
-- Now every task gets a stable integer key in `task_search_keys`; the FTS row
-- uses that key as its rowid, so the triggers address it directly. The key is
-- an INTEGER PRIMARY KEY of its own rather than tasks' implicit rowid, because
-- SQLite may renumber an implicit rowid on VACUUM (and VACUUM INTO, which
-- backups use), which would silently detach the index from its tasks.
--
-- The index is rebuilt from `tasks`, whether or not the old one existed.
-- FTS5 is part of the bundled SQLite (memories_fts, migration 0008, needs it).

DROP TRIGGER IF EXISTS task_search_insert;
DROP TRIGGER IF EXISTS task_search_update;
DROP TRIGGER IF EXISTS task_search_delete;
DROP TABLE IF EXISTS task_search;

CREATE TABLE task_search_keys (
    key     INTEGER PRIMARY KEY,
    task_id TEXT NOT NULL UNIQUE
);

CREATE VIRTUAL TABLE task_search USING fts5(
    task_id UNINDEXED, company_id UNINDEXED, title, description,
    tokenize = 'unicode61 remove_diacritics 2'
);

INSERT INTO task_search_keys (task_id) SELECT id FROM tasks ORDER BY rowid;
INSERT INTO task_search (rowid, task_id, company_id, title, description)
    SELECT k.key, t.id, t.company_id, t.title, t.description
    FROM tasks t JOIN task_search_keys k ON k.task_id = t.id;

CREATE TRIGGER task_search_insert AFTER INSERT ON tasks BEGIN
    INSERT INTO task_search_keys (task_id) VALUES (new.id);
    INSERT INTO task_search (rowid, task_id, company_id, title, description)
        SELECT key, new.id, new.company_id, new.title, new.description
        FROM task_search_keys WHERE task_id = new.id;
END;

CREATE TRIGGER task_search_update AFTER UPDATE OF title, description ON tasks
WHEN old.title IS NOT new.title OR old.description IS NOT new.description BEGIN
    UPDATE task_search SET title = new.title, description = new.description
        WHERE rowid = (SELECT key FROM task_search_keys WHERE task_id = old.id);
END;

CREATE TRIGGER task_search_delete AFTER DELETE ON tasks BEGIN
    DELETE FROM task_search
        WHERE rowid = (SELECT key FROM task_search_keys WHERE task_id = old.id);
    DELETE FROM task_search_keys WHERE task_id = old.id;
END;
