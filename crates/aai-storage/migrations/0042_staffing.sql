-- Staffing: which models may fill which positions, and each employee's
-- ordered fallback chain (crate aai-staffing).

-- The owner's tier per model. No row = unrated. Models are named by provider
-- kind and model id, not by account: the same model on two accounts is one
-- model. Nothing is seeded: every tier comes from a person.
CREATE TABLE staffing_model_tiers (
    provider        TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    tier            TEXT NOT NULL,          -- frontier | strong | standard | light
    set_by_user     TEXT NOT NULL,          -- user id of the person who set it
    set_by_session  TEXT NOT NULL,
    note            TEXT NOT NULL DEFAULT '',
    set_at          TEXT NOT NULL,
    PRIMARY KEY (provider, model_id)
);

-- Append-only history of tier changes, including clearing back to unrated.
CREATE TABLE staffing_tier_log (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    provider        TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    old_tier        TEXT,                   -- NULL = was unrated
    new_tier        TEXT NOT NULL,          -- 'unrated' when cleared
    set_by_user     TEXT NOT NULL,
    set_by_session  TEXT NOT NULL,
    note            TEXT NOT NULL DEFAULT '',
    set_at          TEXT NOT NULL
);
CREATE INDEX idx_staffing_tier_log_model ON staffing_tier_log(provider, model_id, id);

-- Owner-editable staffing settings as JSON documents: 'requirements',
-- 'family_hints', 'suggest_rules'. No row = the built-in defaults.
CREATE TABLE staffing_settings (
    key             TEXT PRIMARY KEY NOT NULL,
    value           TEXT NOT NULL,
    updated_by_user TEXT NOT NULL,
    updated_by_session TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

-- The owner let an unrated model fill one employee's boss position. Kept
-- after revocation, and deliberately without a foreign key to employees, so
-- who allowed what, when and why survives the employee record.
CREATE TABLE staffing_overrides (
    id                  TEXT PRIMARY KEY NOT NULL,
    employee_id         TEXT NOT NULL,
    provider            TEXT NOT NULL,
    model_id            TEXT NOT NULL,
    reason              TEXT NOT NULL,
    granted_by_user     TEXT NOT NULL,
    granted_by_session  TEXT NOT NULL,
    granted_at          TEXT NOT NULL,
    revoked_by_user     TEXT,
    revoked_by_session  TEXT,
    revoked_at          TEXT,
    revoke_reason       TEXT
);
CREATE UNIQUE INDEX idx_staffing_overrides_active
    ON staffing_overrides(employee_id, provider, model_id) WHERE revoked_at IS NULL;
CREATE INDEX idx_staffing_overrides_employee ON staffing_overrides(employee_id, granted_at);

-- Versioned fallback chains. The highest version is in force; an undo saves
-- an earlier version again as a new one (reverted_from), so history is never
-- rewritten. `chain` is the JSON documented in crates/aai-staffing/CHAIN_FORMAT.md.
CREATE TABLE staffing_chains (
    employee_id     TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    version         INTEGER NOT NULL,
    chain           TEXT NOT NULL,
    saved_by_user   TEXT NOT NULL,
    saved_by_session TEXT NOT NULL,
    note            TEXT NOT NULL DEFAULT '',
    reverted_from   INTEGER,
    saved_at        TEXT NOT NULL,
    PRIMARY KEY (employee_id, version)
);

-- A boss's proposal of a model and fallback chain for one hire. The company
-- setting 'boss_setup:<company id>' in staffing_settings decides what happens:
-- ask_me (status pending until the owner decides), auto_within_rules (applied
-- when it passes validation) or off (not accepted at all). Rejected proposals
-- keep the reasons given to the boss; `counts_toward_limit` is cleared when a
-- proposal for the hire is applied or approved, or the owner resets retries.
CREATE TABLE staffing_boss_proposals (
    seq                 INTEGER PRIMARY KEY AUTOINCREMENT,
    id                  TEXT NOT NULL UNIQUE,
    company_id          TEXT NOT NULL,
    boss_id             TEXT NOT NULL,
    hire_id             TEXT NOT NULL,
    chain               TEXT NOT NULL,          -- CHAIN_FORMAT.md JSON
    reason              TEXT NOT NULL,          -- the boss's own explanation
    status              TEXT NOT NULL,          -- pending | applied | approved | declined | rejected | superseded
    problems            TEXT NOT NULL DEFAULT '[]', -- JSON array of strings, for rejected
    counts_toward_limit INTEGER NOT NULL DEFAULT 0,
    chain_version       INTEGER,                -- version written, for applied / approved
    created_at          TEXT NOT NULL,
    decided_by          TEXT,                   -- user id, or 'employee:<id>' for auto_within_rules
    decided_at          TEXT,
    decision_note       TEXT
);
CREATE INDEX idx_staffing_boss_proposals_hire ON staffing_boss_proposals(hire_id, seq);
CREATE INDEX idx_staffing_boss_proposals_company ON staffing_boss_proposals(company_id, status, seq);
