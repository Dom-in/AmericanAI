-- Repository sync (owned by the aai-reposync crate).
--
-- The owner picks which connected repositories agents work on and ticks
-- "Keep up to date" on some of them. For those, a poller watches the base
-- branch and, when it moves, brings every agent worktree and open agent pull
-- request up to date, or asks the owning employee (through a task) to rebase
-- when that cannot be done automatically.

-- Owner-chosen settings, one row per connected repository. No row means the
-- defaults: not selected, not kept up to date.
CREATE TABLE repo_sync_settings (
    repository_id       TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    selected_for_agents INTEGER NOT NULL DEFAULT 0 CHECK (selected_for_agents IN (0, 1)),
    keep_up_to_date     INTEGER NOT NULL DEFAULT 0 CHECK (keep_up_to_date IN (0, 1)),
    -- The branch the clone follows, agents branch from and PRs target.
    -- NULL = the repository's default branch.
    work_branch         TEXT,
    -- direct: agents push to the upstream (origin). fork: origin is the
    -- owner's fork; the work branch is tracked on upstream_remote.
    mode                TEXT NOT NULL DEFAULT 'direct' CHECK (mode IN ('direct', 'fork')),
    upstream_remote     TEXT,
    upstream_url        TEXT,
    -- Agents may create a fresh branch per task (named by branch_pattern).
    allow_new_branches  INTEGER NOT NULL DEFAULT 1 CHECK (allow_new_branches IN (0, 1)),
    branch_pattern      TEXT NOT NULL DEFAULT 'ai/{employee}/{task-slug}',
    interval_seconds    INTEGER NOT NULL DEFAULT 300 CHECK (interval_seconds >= 60),
    strategy            TEXT NOT NULL DEFAULT 'rebase' CHECK (strategy IN ('rebase', 'merge')),
    updated_by_user     TEXT NOT NULL,
    updated_by_session  TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    -- Only a repository agents work on can be kept up to date.
    CHECK (keep_up_to_date = 0 OR selected_for_agents = 1),
    CHECK ((mode = 'fork') = (upstream_remote IS NOT NULL))
);

-- Poller state: what was last seen and when to look next. Written by the
-- scheduler only.
CREATE TABLE repo_sync_state (
    repository_id        TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    last_checked_at      TEXT,
    -- Base-branch head seen at the last successful check.
    last_seen_sha        TEXT,
    -- Base-branch head every agent branch was last fully handled for.
    last_synced_sha      TEXT,
    last_synced_at       TEXT,
    next_check_at        TEXT,
    consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    auth_failures        INTEGER NOT NULL DEFAULT 0 CHECK (auth_failures >= 0),
    last_error           TEXT,
    -- Set when polling stopped itself (repeated authentication failures);
    -- cleared when a person changes the settings.
    stopped_at           TEXT,
    stopped_reason       TEXT,
    CHECK ((stopped_at IS NULL) = (stopped_reason IS NULL))
);

-- Scheduler lookup: repositories due for a check.
CREATE INDEX idx_repo_sync_state_due ON repo_sync_state(next_check_at) WHERE stopped_at IS NULL;

-- Sync history: one row per sync of a repository to a base SHA.
CREATE TABLE repo_sync_runs (
    id            TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    trigger       TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    base_branch   TEXT NOT NULL,
    base_sha      TEXT NOT NULL,
    strategy      TEXT NOT NULL CHECK (strategy IN ('rebase', 'merge')),
    -- Settings in force for the run (aai_reposync::RepoSyncSettings JSON).
    settings      TEXT NOT NULL,
    started_at    TEXT NOT NULL,
    finished_at   TEXT NOT NULL
);
CREATE INDEX idx_repo_sync_runs_repo ON repo_sync_runs(repository_id, started_at);

-- What happened to each branch in a run.
CREATE TABLE repo_sync_outcomes (
    run_id      TEXT NOT NULL REFERENCES repo_sync_runs(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL,
    branch      TEXT NOT NULL,
    pr_number   INTEGER,
    employee_id TEXT,
    worktree_id TEXT,
    kind        TEXT NOT NULL,
    -- Outcome JSON (aai_reposync::Outcome).
    detail      TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);

-- The head this crate last pushed to an agent branch: the lease for the next
-- --force-with-lease.
CREATE TABLE repo_sync_leases (
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch        TEXT NOT NULL,
    pushed_sha    TEXT NOT NULL,
    pushed_at     TEXT NOT NULL,
    PRIMARY KEY (repository_id, branch)
);

-- Rebase requests handed to employees as tasks. At most one open request per
-- branch (so one PR never gets several open rebase tasks); closing a request
-- keeps the row as history.
CREATE TABLE repo_sync_rebase_tasks (
    id            TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch        TEXT NOT NULL,
    pr_number     INTEGER,
    employee_id   TEXT NOT NULL,
    -- NULL while the task is being created (the row is the claim).
    task_id       TEXT,
    base_sha      TEXT NOT NULL,
    reason        TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    closed_at     TEXT
);
CREATE UNIQUE INDEX idx_repo_sync_rebase_tasks_open
    ON repo_sync_rebase_tasks(repository_id, branch)
    WHERE closed_at IS NULL;

-- PRs the owner confirmed to move from a previous work branch to the current
-- one. Never written without a person; done_at is set once the PR's target
-- was changed.
CREATE TABLE repo_sync_retargets (
    repository_id        TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch               TEXT NOT NULL,
    pr_number            INTEGER,
    from_branch          TEXT NOT NULL,
    to_branch            TEXT NOT NULL,
    confirmed_by_user    TEXT NOT NULL,
    confirmed_by_session TEXT NOT NULL,
    confirmed_at         TEXT NOT NULL,
    done_at              TEXT,
    PRIMARY KEY (repository_id, branch)
);

-- With "Agents may create new branches" off, the existing branches the owner
-- assigned to tasks. One branch serves one task at a time.
CREATE TABLE repo_sync_branch_assignments (
    repository_id       TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch              TEXT NOT NULL,
    task_id             TEXT NOT NULL,
    employee_id         TEXT NOT NULL,
    assigned_by_user    TEXT NOT NULL,
    assigned_by_session TEXT NOT NULL,
    assigned_at         TEXT NOT NULL,
    PRIMARY KEY (repository_id, branch)
);
CREATE INDEX idx_repo_sync_branch_assignments_task ON repo_sync_branch_assignments(task_id);

-- Owner requests to delete stale agent branches. Nothing is deleted until the
-- approval is granted; executing the request is recorded here (who, when, what).
CREATE TABLE repo_sync_cleanups (
    id                   TEXT PRIMARY KEY NOT NULL,
    repository_id        TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- JSON array of branch names.
    branches             TEXT NOT NULL,
    approval_id          TEXT NOT NULL,
    requested_by_user    TEXT NOT NULL,
    requested_by_session TEXT NOT NULL,
    requested_at         TEXT NOT NULL,
    executed_by_user     TEXT,
    executed_by_session  TEXT,
    executed_at          TEXT,
    -- JSON: per-branch result (aai_reposync::CleanupResult).
    result               TEXT,
    CHECK ((executed_at IS NULL) = (result IS NULL))
);
CREATE INDEX idx_repo_sync_cleanups_repo ON repo_sync_cleanups(repository_id, requested_at);
