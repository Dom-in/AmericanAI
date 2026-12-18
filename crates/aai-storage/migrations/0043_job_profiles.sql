-- Owner-made job profiles (crate aai-jobs).
--
-- Built-in profiles (Researcher, Reverse Engineer, ...) live in code and are
-- never stored here. A custom profile is created, edited, cloned and deleted
-- only by a signed-in person; who and in which session is recorded.
-- `spec` is the validated JSON of aai_jobs::JobSpec. `title_key` is the
-- normalised title, unique so two profiles never share a name. `version`
-- counts edits, for optimistic concurrency.

CREATE TABLE job_profiles (
    id              TEXT PRIMARY KEY CHECK (id LIKE 'custom:%'),
    title           TEXT NOT NULL,
    title_key       TEXT NOT NULL,
    spec            TEXT NOT NULL,
    cloned_from     TEXT,
    version         INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_by      TEXT NOT NULL,
    created_session TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_by      TEXT NOT NULL,
    updated_session TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_job_profiles_title_key ON job_profiles(title_key);

-- The owner's recorded purpose and authorisation for analysis work on a
-- task (Reverse Engineer, Security Auditor). Written only by a signed-in
-- person; every reverse-engineering tool call checks that the task has an
-- active record listing the target file (aai_jobs::AuthorisationGate).
-- `files` is a JSON array of workspace-relative paths (a trailing '/' marks a
-- folder). No foreign key to tasks, so a record survives task archiving for
-- the audit trail; revoking sets revoked_at.
CREATE TABLE analysis_authorisations (
    task_id     TEXT PRIMARY KEY,
    company_id  TEXT NOT NULL,
    purpose     TEXT NOT NULL CHECK (purpose IN ('interoperability', 'security_research', 'debugging', 'compatibility')),
    statement   TEXT NOT NULL,
    files       TEXT NOT NULL,
    recorded_by TEXT NOT NULL,
    session_id  TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    revoked_at  TEXT
);
CREATE INDEX idx_analysis_authorisations_company ON analysis_authorisations(company_id);
