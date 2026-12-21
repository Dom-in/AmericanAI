-- Which Knowledge Base passages the app handed to an employee, and for which
-- piece of work (crate aai-memory, `knowledge`). It is what an answer's
-- sources are shown from: what the employee writes about them is only words.
-- Names and numbers, never the text.
CREATE TABLE knowledge_handed_over (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    work        TEXT NOT NULL,       -- 'run:<id>' or, for a chat answer of an agent program, 'reply:<id>'
    document_id TEXT NOT NULL,       -- kept when the document is deleted
    title       TEXT NOT NULL,       -- as it was then
    version     INTEGER NOT NULL,
    first_part  INTEGER NOT NULL,
    last_part   INTEGER NOT NULL,
    at          TEXT NOT NULL,
    UNIQUE (work, document_id, version, first_part, last_part)
);
CREATE INDEX idx_knowledge_handed_over_company ON knowledge_handed_over(company_id);
