-- The Knowledge Base: documents and notes the owner adds per company, which
-- employees search and read with their tools (crate aai-memory, `knowledge`).
--
-- Who may read a document is decided from these tables and `employees` on
-- every search and every read. Whatever a document depended on can only
-- disappear in the closed direction: without its department nobody is in it,
-- without its named readers nobody is on the list.

CREATE TABLE knowledge_documents (
    seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    id            TEXT NOT NULL UNIQUE,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL,
    file_name     TEXT,                    -- the file it was filled from; NULL for a note
    chars         INTEGER NOT NULL,        -- length of the body, so lists need not read it
    audience      TEXT NOT NULL CHECK (audience IN ('company', 'department', 'employees')),
    department_id TEXT REFERENCES departments(id) ON DELETE SET NULL,   -- audience = 'department'
    version       INTEGER NOT NULL DEFAULT 1,
    author        TEXT NOT NULL,           -- who saved it last, for showing only
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX idx_knowledge_documents_company ON knowledge_documents(company_id, updated_at);
CREATE INDEX idx_knowledge_documents_department ON knowledge_documents(department_id);

-- The named readers of a document with audience = 'employees'.
CREATE TABLE knowledge_readers (
    document_seq INTEGER NOT NULL REFERENCES knowledge_documents(seq) ON DELETE CASCADE,
    employee_id  TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    PRIMARY KEY (document_seq, employee_id)
);
CREATE INDEX idx_knowledge_readers_employee ON knowledge_readers(employee_id);

-- A document is searched and read in passages, numbered from 1. Their text is
-- in the index below under the same rowid.
CREATE TABLE knowledge_passages (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    document_seq INTEGER NOT NULL REFERENCES knowledge_documents(seq) ON DELETE CASCADE,
    part         INTEGER NOT NULL,
    UNIQUE (document_seq, part)
);

-- No stemmer: the one SQLite has knows only English. The search asks for
-- word beginnings instead.
CREATE VIRTUAL TABLE knowledge_fts USING fts5(
    title,
    text,
    tokenize = 'unicode61 remove_diacritics 2'
);
-- Deleted text must leave the index, not just be marked as deleted.
INSERT INTO knowledge_fts(knowledge_fts, rank) VALUES ('secure-delete', 1);

-- Fires for every way a passage goes: an edit, a deleted document, a deleted company.
CREATE TRIGGER knowledge_passages_delete AFTER DELETE ON knowledge_passages BEGIN
    DELETE FROM knowledge_fts WHERE rowid = old.seq;
END;
