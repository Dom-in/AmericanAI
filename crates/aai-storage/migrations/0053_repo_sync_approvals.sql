-- Owner approvals asked for by repository sync (aai-app, repos/approvals.rs).
--
-- Repository sync asks a person before it pushes to an agent branch when
-- the company's approval policy wants one, and before it deletes stale
-- agent branches. Tool-call approvals (`tool_approvals`) belong to an
-- employee's run; these do not, so they have their own queue.

CREATE TABLE repo_sync_approvals (
    id             TEXT PRIMARY KEY NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('push', 'cleanup')),
    repository_id  TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- What is asked: for a push the repository, branch, base and lease; for
    -- a cleanup the branch list. Pushes with the same key share one row.
    subject_key    TEXT NOT NULL,
    subject        TEXT NOT NULL,
    summary        TEXT NOT NULL,
    status         TEXT NOT NULL DEFAULT 'pending'
                   CHECK (status IN ('pending', 'approved', 'rejected', 'used')),
    requested_at   TEXT NOT NULL,
    decided_by     TEXT,
    decided_at     TEXT,
    CHECK ((status = 'pending') = (decided_at IS NULL))
);

CREATE INDEX idx_repo_sync_approvals_pending
    ON repo_sync_approvals(repository_id, status, subject_key);
