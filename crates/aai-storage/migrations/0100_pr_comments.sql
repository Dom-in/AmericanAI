-- Fix tasks from pull request review comments (owned by aai-ciwatch).
--
-- Reads the review comments on open pull requests opened by AI employees
-- (the PRs listed in ci_watch_prs). Comments by the GitHub logins the owner
-- listed become fix tasks for the employee who owns the PR, with a cap per
-- PR. Nothing is written back to GitHub.

-- Owner settings, one row per connected repository. No row = off.
CREATE TABLE pr_comment_settings (
    repository_id TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    enabled       INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    max_fix_tasks INTEGER NOT NULL DEFAULT 3 CHECK (max_fix_tasks BETWEEN 1 AND 10),
    -- JSON array of {login, since}: only comments this login wrote at or
    -- after `since` count, so switching this on never files old comments.
    reviewers_json TEXT NOT NULL DEFAULT '[]',
    -- GitHub asked us to back off until this time (rate limit).
    rate_limited_until TEXT,
    updated_at    TEXT NOT NULL
);

-- Poll state per pull request. The PR itself is the ci_watch_prs row.
CREATE TABLE pr_comment_prs (
    repository_id      TEXT NOT NULL,
    pr_number          INTEGER NOT NULL,
    -- Conditional-request validators. Stored only once everything in the
    -- response they validate was handled.
    pr_etag            TEXT,
    reviews_etag       TEXT,
    comments_etag      TEXT,
    -- Tasks created since a listed reviewer last approved the PR.
    fix_tasks          INTEGER NOT NULL DEFAULT 0 CHECK (fix_tasks >= 0),
    owner_notified_at  TEXT,
    next_check_at      TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
    last_error         TEXT,
    last_checked_at    TEXT,
    updated_at         TEXT NOT NULL,
    PRIMARY KEY (repository_id, pr_number),
    FOREIGN KEY (repository_id, pr_number) REFERENCES ci_watch_prs(repository_id, pr_number) ON DELETE CASCADE
);

-- One row per handled comment or approval: the deduplication key. Ids only,
-- never the comment's text. task_id is NULL while the task is being created.
CREATE TABLE pr_comment_handled (
    repository_id TEXT NOT NULL,
    pr_number     INTEGER NOT NULL,
    -- 'inline': a comment on a line; 'review': a review's summary;
    -- 'approval': an approval that reset the task counter.
    kind          TEXT NOT NULL CHECK (kind IN ('inline', 'review', 'approval')),
    github_id     INTEGER NOT NULL,
    outcome       TEXT NOT NULL CHECK (outcome IN ('task', 'owner_notified', 'suppressed', 'reset')),
    task_id       TEXT,
    created_at    TEXT NOT NULL,
    PRIMARY KEY (repository_id, pr_number, kind, github_id),
    FOREIGN KEY (repository_id, pr_number) REFERENCES pr_comment_prs(repository_id, pr_number) ON DELETE CASCADE
);
