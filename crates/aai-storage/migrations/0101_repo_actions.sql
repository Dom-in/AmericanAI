-- Repository actions (aai-projectkit src/actions): for each connected
-- repository, one setup script and named commands (run tests, start the dev
-- server) that the owner approved word for word, and what happened each time
-- one ran.
--
-- Only approved commands are stored: editing one is approving a new text.
-- `sha256` covers everything that decides what runs (command, folder, time
-- limit and the content of the files the command names). It is recomputed
-- from the row before every run. `seal` is an HMAC of the id, repository and
-- `sha256` with a key kept in the OS credential store, not in this database:
-- something that can write this file cannot store a command that runs.
CREATE TABLE repo_actions (
    id                TEXT PRIMARY KEY NOT NULL,
    repository_id     TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    kind              TEXT NOT NULL CHECK (kind IN ('setup', 'test', 'build', 'server', 'other')),
    name              TEXT NOT NULL,
    command           TEXT NOT NULL,
    -- Repository-relative; NULL = the repository's top folder.
    working_directory TEXT,
    -- NULL for a server: it runs until stopped (or the fixed upper limit).
    timeout_secs      INTEGER CHECK (timeout_secs IS NULL OR timeout_secs > 0),
    -- JSON array of {path, sha256}.
    pinned_files      TEXT NOT NULL,
    sha256            TEXT NOT NULL,
    seal              TEXT NOT NULL,
    approved_by       TEXT NOT NULL,
    approved_at       TEXT NOT NULL,
    UNIQUE (repository_id, name)
);
-- One setup script per repository.
CREATE UNIQUE INDEX repo_actions_one_setup ON repo_actions (repository_id) WHERE kind = 'setup';

CREATE TABLE repo_action_runs (
    id             TEXT PRIMARY KEY NOT NULL,
    -- Kept when the action is removed; the run carries its own copy of what ran.
    action_id      TEXT REFERENCES repo_actions(id) ON DELETE SET NULL,
    repository_id  TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- The task whose work folder it ran in; NULL = the repository's own clone.
    task_id        TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    kind           TEXT NOT NULL,
    name           TEXT NOT NULL,
    command        TEXT NOT NULL,
    sha256         TEXT NOT NULL,
    folder         TEXT NOT NULL,
    -- running, passed, failed, timed_out, stopped, not_started, interrupted
    status         TEXT NOT NULL,
    exit_code      INTEGER,
    -- What it printed, secrets removed, the oldest part cut when long.
    output         TEXT NOT NULL DEFAULT '',
    output_cut     INTEGER NOT NULL DEFAULT 0 CHECK (output_cut IN (0, 1)),
    error          TEXT,
    head_commit    TEXT,
    -- Digest of the folder's files when it finished; NULL when they changed
    -- while it ran or could not be read. Proof needs it to match.
    tree_digest    TEXT,
    uncommitted    INTEGER NOT NULL DEFAULT 0 CHECK (uncommitted IN (0, 1)),
    started_by     TEXT NOT NULL,
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    -- Set once the owner used the run as proof for a criterion of its task.
    proof_criterion INTEGER,
    proof_at        TEXT
);
CREATE INDEX repo_action_runs_by_repo ON repo_action_runs (repository_id, started_at);

-- Where new work folders of a repository start, per branch: the commit the
-- app itself last read. Every work folder shares the clone's branches and
-- can move them, so the branch alone is not trusted. 'remote': fetched by
-- the app from the remote into a ref of its own; 'local': the local branch
-- as the app read it, which must still match when a folder is made.
CREATE TABLE git_start_points (
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    branch        TEXT NOT NULL,
    commit_id     TEXT NOT NULL,
    source        TEXT NOT NULL CHECK (source IN ('remote', 'local')),
    recorded_at   TEXT NOT NULL,
    PRIMARY KEY (repository_id, branch)
);
