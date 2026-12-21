-- Finished work and pull requests (aai-git proposals, aai-app repos/finish).

-- What the owner chose for finished work in a repository. No row: nobody has
-- chosen yet, and pull requests are only prepared. An `auto_pr` row is the
-- owner's standing permission to push a task's own branch and open a pull
-- request from it into the work branch; setting it back to `manual` takes
-- the permission away.
CREATE TABLE git_finish_choices (
    repository_id TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    mode          TEXT NOT NULL CHECK (mode IN ('manual', 'auto_pr')),
    chosen_by     TEXT NOT NULL,
    chosen_at     TEXT NOT NULL
);

-- The pull request of one task branch: title, text and files as prepared,
-- and what became of it.
CREATE TABLE git_proposals (
    id            TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch        TEXT NOT NULL,
    task_id       TEXT,
    employee_id   TEXT,
    base_branch   TEXT NOT NULL,
    -- The commit to publish; pushes name it, never a branch a work folder can move.
    head_commit   TEXT NOT NULL,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL,
    files         TEXT NOT NULL DEFAULT '[]',
    -- ready: waits to be opened (or, with a number, to be updated).
    -- open: the pull request on the host has this commit.
    -- blocked: the repository's rules refused the change.
    state         TEXT NOT NULL CHECK (state IN ('ready', 'open', 'blocked')),
    -- Why it was not opened, when something stood in the way.
    problem       TEXT,
    pr_number     INTEGER,
    pr_url        TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    UNIQUE (repository_id, branch)
);
CREATE INDEX idx_git_proposals_task ON git_proposals(task_id);
