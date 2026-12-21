-- A company's handbook: standing instructions the owner writes once for
-- every current and future employee of the company (aai-workforce
-- src/handbook.rs). Every save is a new row, so the history is complete and
-- the current handbook is the highest version. An empty body is a version
-- too: the owner cleared the handbook. Rows are never updated.
--
-- The handbook is text in the prompt and nothing else: no code reads it for
-- permissions, grants, approval rules or policy.
CREATE TABLE company_handbook_versions (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    -- 1, 2, 3, ... per company.
    version     INTEGER NOT NULL,
    body        TEXT NOT NULL,
    -- The owner's optional note on what changed.
    note        TEXT,
    -- Who saved it, as shown in the history (the audit trail has the actor).
    author      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (company_id, version)
);
