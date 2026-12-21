-- Test runs (aai-projectkit src/testruns, aai-app src/test_runs): what an
-- employee's test command really ended with. Written only by the app, around
-- the command it runs itself: no tool and no screen can write a result.
CREATE TABLE employee_test_runs (
    -- UUIDv7: newest first is id order, here and in repo_action_runs.
    id              TEXT PRIMARY KEY NOT NULL,
    company_id      TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id     TEXT NOT NULL,
    -- The agent run whose tool call this was.
    agent_run_id    TEXT NOT NULL,
    task_id         TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    -- The repository of the work folder it ran in; NULL = not in one.
    repository_id   TEXT REFERENCES git_repositories(id) ON DELETE SET NULL,
    command         TEXT NOT NULL,
    -- The work folder, or the folder it ran in when that is not in one.
    folder          TEXT NOT NULL,
    -- Where in the work folder it ran; NULL = its top.
    subfolder       TEXT,
    -- The folder is the work folder of task_id itself, not another task's.
    own_folder      INTEGER NOT NULL DEFAULT 0 CHECK (own_folder IN (0, 1)),
    -- running, passed, failed, no_tests, unclear, timed_out, stopped,
    -- not_started, interrupted
    status          TEXT NOT NULL,
    exit_code       INTEGER,
    output_cut      INTEGER NOT NULL DEFAULT 0 CHECK (output_cut IN (0, 1)),
    error           TEXT,
    -- Read from the output of a known test tool; NULL = not known.
    tests_passed    INTEGER,
    tests_failed    INTEGER,
    tests_skipped   INTEGER,
    -- The folder's HEAD when it started, whether files differed from it, and
    -- the digest of the code (what git ignores left out). NULL digest: the
    -- code changed while it ran or could not be read.
    commit_id       TEXT,
    uncommitted     INTEGER NOT NULL DEFAULT 0 CHECK (uncommitted IN (0, 1)),
    code_digest     TEXT,
    started_at      TEXT NOT NULL,
    finished_at     TEXT,
    -- Set once a person used the run as proof for a criterion of its task.
    proof_criterion INTEGER,
    proof_at        TEXT,
    -- What it printed, secrets removed, bounded. Last: lists do not read it.
    output          TEXT NOT NULL DEFAULT ''
);
CREATE INDEX employee_test_runs_by_company ON employee_test_runs (company_id, id);
CREATE INDEX employee_test_runs_by_task ON employee_test_runs (task_id, id);

-- The same facts for a test the owner ran from an approved action.
ALTER TABLE repo_action_runs ADD COLUMN tests_passed INTEGER;
ALTER TABLE repo_action_runs ADD COLUMN tests_failed INTEGER;
ALTER TABLE repo_action_runs ADD COLUMN tests_skipped INTEGER;
ALTER TABLE repo_action_runs ADD COLUMN code_commit TEXT;
ALTER TABLE repo_action_runs ADD COLUMN code_uncommitted INTEGER;
ALTER TABLE repo_action_runs ADD COLUMN code_digest TEXT;
CREATE INDEX repo_action_runs_by_task ON repo_action_runs (task_id, id);
