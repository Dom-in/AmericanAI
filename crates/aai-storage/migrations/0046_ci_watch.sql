-- CI watch (owned by the aai-ciwatch crate).
--
-- Watches GitHub Actions on open pull requests opened by AI employees (the
-- git_trace rows aai-git writes) on repositories where the owner enabled it.
-- When CI fails on a PR's head commit, the owning employee gets one fix task
-- per (PR, head SHA); after a capped number of attempts the owner is told
-- instead. Nothing here is ever written back to GitHub.

-- Owner switch, one row per connected repository. No row = disabled.
CREATE TABLE ci_watch_settings (
    repository_id    TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    enabled          INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    max_fix_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_fix_attempts BETWEEN 1 AND 10),
    -- GitHub asked us to back off until this time (rate limit).
    rate_limited_until TEXT,
    updated_at       TEXT NOT NULL
);

-- Poll state per watched pull request.
CREATE TABLE ci_watch_prs (
    repository_id      TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    pr_number          INTEGER NOT NULL CHECK (pr_number > 0),
    employee_id        TEXT NOT NULL,
    -- The task the PR was opened for, when known (git_trace.task_id).
    source_task_id     TEXT,
    head_sha           TEXT,
    -- Conditional-request validators and the compact data they validate.
    pr_etag            TEXT,
    runs_etag          TEXT,
    checks_etag        TEXT,
    runs_json          TEXT NOT NULL DEFAULT '[]',
    checks_json        TEXT NOT NULL DEFAULT '[]',
    ci_state           TEXT NOT NULL DEFAULT 'unknown' CHECK (ci_state IN
        ('unknown', 'none', 'pending', 'passed', 'failed', 'cancelled', 'infrastructure', 'action_required')),
    -- JSON array of failing job/check names for the UI.
    failing_json       TEXT NOT NULL DEFAULT '[]',
    -- Fix tasks created since CI was last green on a new head.
    fix_attempts       INTEGER NOT NULL DEFAULT 0 CHECK (fix_attempts >= 0),
    owner_notified_at  TEXT,
    closed_at          TEXT,
    next_check_at      TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
    last_error         TEXT,
    last_checked_at    TEXT,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL,
    PRIMARY KEY (repository_id, pr_number)
);
CREATE INDEX idx_ci_watch_prs_due ON ci_watch_prs(repository_id, next_check_at) WHERE closed_at IS NULL;

-- One row per (PR, head SHA) that failed: the deduplication key. The row is
-- the claim; task_id is NULL while the task is being created.
CREATE TABLE ci_watch_failures (
    repository_id TEXT NOT NULL,
    pr_number     INTEGER NOT NULL,
    head_sha      TEXT NOT NULL,
    outcome       TEXT NOT NULL CHECK (outcome IN ('task', 'owner_notified', 'suppressed')),
    -- 1-based fix attempt this failure produced (0 when no task was created).
    attempt       INTEGER NOT NULL CHECK (attempt >= 0),
    task_id       TEXT,
    -- FailureSummary JSON (job/step names, run ids and attempts; no log text).
    summary       TEXT NOT NULL,
    flaky         INTEGER NOT NULL DEFAULT 0 CHECK (flaky IN (0, 1)),
    created_at    TEXT NOT NULL,
    PRIMARY KEY (repository_id, pr_number, head_sha),
    FOREIGN KEY (repository_id, pr_number) REFERENCES ci_watch_prs(repository_id, pr_number) ON DELETE CASCADE
);

-- Jobs/steps that failed and then passed on a re-run of the same commit.
CREATE TABLE ci_watch_flaky (
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    pr_number     INTEGER NOT NULL,
    head_sha      TEXT NOT NULL,
    run_id        INTEGER NOT NULL,
    job_name      TEXT NOT NULL,
    step_name     TEXT NOT NULL,
    detected_at   TEXT NOT NULL,
    PRIMARY KEY (repository_id, head_sha, run_id, job_name, step_name)
);
CREATE INDEX idx_ci_watch_flaky_pr ON ci_watch_flaky(repository_id, pr_number);
