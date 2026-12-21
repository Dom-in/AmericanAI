-- Automations started by GitHub (aai-app automations/github).
--
-- One row per automation that waits for something on a connected repository:
-- a new issue, a label, or a review comment. The app asks GitHub every few
-- minutes; nothing listens for requests. An event only counts when the person
-- behind it is on the automation's list of people, by GitHub's numeric id (a
-- login can be given up and taken by someone else).
CREATE TABLE github_watches (
    workflow_id        TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    repository_id      TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    event              TEXT NOT NULL CHECK (event IN ('issue_opened', 'label_added', 'review_comment')),
    -- Only for label_added.
    label              TEXT,
    -- JSON array of {login, id}.
    people             TEXT NOT NULL,
    -- First check since the automation was switched on; NULL = not looked yet.
    baseline_at        TEXT,
    -- The newest item that already existed at the first check (GitHub's clock).
    -- Nothing up to this instant ever starts a run.
    start_after        TEXT,
    -- The newest item of the last check that left nothing waiting.
    newest_item_at     TEXT,
    etag               TEXT,
    next_check_at      TEXT,
    rate_limited_until TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
    last_error         TEXT,
    last_checked_at    TEXT,
    created_at         TEXT NOT NULL
);
CREATE INDEX idx_github_watches_repo ON github_watches(repository_id);

-- What was done with each item seen. Holds no issue or comment text.
CREATE TABLE github_watch_items (
    workflow_id TEXT NOT NULL REFERENCES github_watches(workflow_id) ON DELETE CASCADE,
    item_id     INTEGER NOT NULL,
    number      INTEGER NOT NULL,
    actor       TEXT,
    happened_at TEXT NOT NULL,
    -- waiting: will be tried again (run limit reached, emergency stop).
    outcome     TEXT NOT NULL CHECK (outcome IN ('started', 'waiting', 'ignored', 'skipped')),
    reason      TEXT,
    run_id      TEXT,
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (workflow_id, item_id)
);
CREATE INDEX idx_github_watch_items_recent ON github_watch_items(workflow_id, happened_at);
