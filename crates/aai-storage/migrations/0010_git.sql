-- Repository integration (aai-git).
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by
-- Rust types. project_id / task_id / employee_id are ids owned by other
-- subsystems; they are deliberately not foreign keys so repository history
-- (traceability, claims) outlives the entity it points at.

-- A connection to a Git hosting provider. The access token is NOT stored here:
-- token_ref is an opaque reference into the OS credential store.
CREATE TABLE git_accounts (
    id           TEXT PRIMARY KEY NOT NULL,
    provider     TEXT NOT NULL,              -- github | gitlab | gitea | forgejo | bitbucket
    display_name TEXT NOT NULL,
    auth_kind    TEXT NOT NULL,              -- personal_access_token | ...
    base_url     TEXT,                       -- API base; NULL = provider default
    login        TEXT,                       -- account login as reported by the provider
    token_ref    TEXT,
    enabled      INTEGER NOT NULL DEFAULT 1,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);

-- A repository connected to a project. account_id NULL = local-only repository.
CREATE TABLE git_repositories (
    id             TEXT PRIMARY KEY NOT NULL,
    account_id     TEXT REFERENCES git_accounts(id) ON DELETE CASCADE,
    project_id     TEXT,
    owner          TEXT NOT NULL,
    name           TEXT NOT NULL,
    default_branch TEXT NOT NULL,
    local_path     TEXT,
    pr_mode        TEXT NOT NULL,            -- manual | auto_pr | auto_merge
    merge_strategy TEXT NOT NULL,            -- merge | squash | rebase
    policy         TEXT NOT NULL,            -- RepoPolicy JSON
    templates      TEXT NOT NULL,            -- Templates JSON
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    UNIQUE (account_id, owner, name)
);
CREATE INDEX idx_git_repositories_project ON git_repositories(project_id);

-- Registry of managed worktrees: one per agent/task, so parallel agents never
-- share a working directory. Survives restarts; reconciled against git on start.
CREATE TABLE git_worktrees (
    id            TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT REFERENCES git_repositories(id) ON DELETE SET NULL,
    repo_root     TEXT NOT NULL,
    path          TEXT NOT NULL UNIQUE,
    branch        TEXT NOT NULL,
    base_ref      TEXT NOT NULL,
    base_commit   TEXT NOT NULL,
    employee_id   TEXT,
    task_id       TEXT,
    status        TEXT NOT NULL,             -- active | stale | removed
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX idx_git_worktrees_root ON git_worktrees(repo_root, status);
CREATE INDEX idx_git_worktrees_task ON git_worktrees(task_id);

-- Traceability: request -> task -> branch -> commits -> PR -> merge -> release.
CREATE TABLE git_trace (
    id            TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    task_id       TEXT,
    employee_id   TEXT,
    issue_number  INTEGER,
    branch        TEXT NOT NULL,
    base_branch   TEXT,
    commits       TEXT NOT NULL DEFAULT '[]', -- JSON array of commit ids, oldest first
    pr_number     INTEGER,
    pr_url        TEXT,
    pr_state      TEXT,                       -- draft_prepared | open | merged | closed
    merge_commit  TEXT,
    merged_at     TEXT,
    release_tag   TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    UNIQUE (repository_id, branch)
);
CREATE INDEX idx_git_trace_task ON git_trace(task_id);
CREATE INDEX idx_git_trace_pr ON git_trace(repository_id, pr_number);

-- Issue watcher configuration and polling cursor, one per connected repository.
CREATE TABLE git_issue_watches (
    id                 TEXT PRIMARY KEY NOT NULL,
    repository_id      TEXT NOT NULL UNIQUE REFERENCES git_repositories(id) ON DELETE CASCADE,
    enabled            INTEGER NOT NULL DEFAULT 1,
    config             TEXT NOT NULL,         -- WatchConfig JSON
    started_at         TEXT NOT NULL,
    cursor_since       TEXT,                  -- issues updated at/after this are fetched next
    etag               TEXT,                  -- ETag of the last fully drained poll
    last_polled_at     TEXT,
    rate_limited_until TEXT,
    last_error         TEXT,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);

-- An issue is claimed exactly once per repository: the UNIQUE constraint is the
-- lock that stops two polls (or two machines) starting the same issue twice.
CREATE TABLE git_issue_claims (
    id            TEXT PRIMARY KEY NOT NULL,
    watch_id      TEXT REFERENCES git_issue_watches(id) ON DELETE SET NULL,
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    issue_number  INTEGER NOT NULL,
    issue_url     TEXT NOT NULL DEFAULT '',
    issue_updated_at TEXT NOT NULL,         -- issue update time when claimed; lets a release rewind the cursor
    state         TEXT NOT NULL,              -- claimed | task_created | in_progress | pr_opened | merged | closed | abandoned
    task_id       TEXT,
    employee_id   TEXT,
    pr_number     INTEGER,
    note          TEXT,
    claimed_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    UNIQUE (repository_id, issue_number)
);
CREATE INDEX idx_git_issue_claims_state ON git_issue_claims(repository_id, state);
CREATE INDEX idx_git_issue_claims_task ON git_issue_claims(task_id);
