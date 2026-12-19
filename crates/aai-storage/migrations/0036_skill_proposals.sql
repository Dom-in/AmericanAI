-- Skills learned from work (aai-skills): proposals drafted from reviewed tasks
-- or saved runs, and the curator lifecycle of installed skills.
--
-- A proposal is untrusted text drafted from an employee's run. It is never
-- visible to an agent: only the owner approving it turns it into a package
-- version (through the normal scan → review → approve pipeline), and that
-- package can never request more than `ceiling`, the permissions the source
-- task had. Ids of companies, employees, tasks and runs are opaque here and
-- deliberately not foreign keys.

CREATE TABLE skill_proposals (
    id             TEXT PRIMARY KEY NOT NULL,
    origin         TEXT NOT NULL,                -- reviewed_task | saved_run
    state          TEXT NOT NULL,                -- pending | approving | approved | rejected
    revision       INTEGER NOT NULL,             -- bumped on every edit; approvals name the revision they saw
    company_id     TEXT NOT NULL,
    employee_id    TEXT NOT NULL,                -- whose work it was learned from
    task_id        TEXT NOT NULL,
    source_ref     TEXT NOT NULL,                -- review decision or run the proposal came from (dedupe key)
    skill_name     TEXT NOT NULL,
    skill_md       TEXT NOT NULL,                -- the drafted (or owner-edited) SKILL.md
    ceiling        TEXT NOT NULL,                -- Permissions JSON the source task had
    findings       TEXT NOT NULL,                -- [Finding] JSON from the static text scan of skill_md
    proposed_by    TEXT NOT NULL,
    edited_by      TEXT,
    decided_by     TEXT,
    decided_at     TEXT,
    decision_note  TEXT,                         -- rejection reason
    package_id     TEXT,                         -- set when approved
    version        TEXT,
    last_error     TEXT,                         -- why the last approval attempt failed
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
-- Recording the same review (or saving the same run) twice yields the same proposal.
CREATE UNIQUE INDEX idx_skill_proposals_source ON skill_proposals(task_id, source_ref);
CREATE INDEX idx_skill_proposals_state ON skill_proposals(state, created_at);

-- Curator state of an installed skill. No row means `active`, not pinned, not locked.
CREATE TABLE skill_lifecycle (
    package_id       TEXT NOT NULL REFERENCES skill_packages(id) ON DELETE CASCADE,
    skill_name       TEXT NOT NULL,
    state            TEXT NOT NULL,              -- active | stale | archived
    pinned           INTEGER NOT NULL DEFAULT 0, -- the curator never changes its state
    locked           INTEGER NOT NULL DEFAULT 0, -- nobody changes its state or replaces it until unlocked
    state_changed_at TEXT NOT NULL,
    revived_at       TEXT,                       -- last manual restore; idle time is counted from here at the latest
    reason           TEXT,
    updated_by       TEXT NOT NULL,
    PRIMARY KEY (package_id, skill_name)
);
CREATE INDEX idx_skill_lifecycle_state ON skill_lifecycle(state);
