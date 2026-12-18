-- Project setup (owned by the aai-projectkit crate).
--
-- For each connected repository: the detected project profile, the check
-- plan that mirrors its CI and CONTRIBUTING (detected, and the owner's edited
-- copy), build resource settings, and the checks each run recorded. Also the
-- owner's requests to have an employee install a missing prerequisite.
-- Everything derived from repository files is stored as data (JSON).

CREATE TABLE project_profiles (
    repository_id TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- ProjectProfile JSON.
    profile       TEXT NOT NULL,
    head_commit   TEXT,
    detected_at   TEXT NOT NULL
);

CREATE TABLE project_check_plans (
    repository_id    TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- CheckPlan JSON as last detected.
    detected_plan    TEXT NOT NULL,
    -- CheckPlan JSON as the owner edited it; NULL = use the detected plan.
    owner_plan       TEXT,
    -- Set when detection found a different plan than the one the owner's edit started from.
    detected_differs INTEGER NOT NULL DEFAULT 0 CHECK (detected_differs IN (0, 1)),
    -- Bumped on every change; owner edits must name the revision they started from.
    revision         INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
    updated_by       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    CHECK (owner_plan IS NOT NULL OR detected_differs = 0)
);

CREATE TABLE project_build_settings (
    repository_id       TEXT PRIMARY KEY NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- Shared build output folder for all of the repository's worktrees; NULL = per worktree.
    target_dir          TEXT,
    max_parallel_builds INTEGER NOT NULL DEFAULT 1 CHECK (max_parallel_builds BETWEEN 1 AND 16),
    min_free_disk_gb    INTEGER NOT NULL DEFAULT 15 CHECK (min_free_disk_gb BETWEEN 0 AND 4096),
    updated_by          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

-- Checks a run executed through the approved command path, for the
-- pull request's "How I tested" section.
CREATE TABLE project_check_results (
    run_id        TEXT NOT NULL,
    seq           INTEGER NOT NULL CHECK (seq >= 1),
    repository_id TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    step_id       TEXT NOT NULL,
    command       TEXT NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('passed', 'failed', 'skipped')),
    exit_code     INTEGER,
    duration_ms   INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
    detail        TEXT,
    recorded_at   TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);
CREATE INDEX idx_project_check_results_repo ON project_check_results(repository_id, recorded_at);

-- Owner requests to install a missing prerequisite. Created only by a
-- person clicking Download; that click pre-approves exactly one use of the
-- recipe's command (bound to its SHA-256) for 30 minutes.
CREATE TABLE project_install_requests (
    id                     TEXT PRIMARY KEY NOT NULL,
    prereq_id              TEXT NOT NULL,
    recipe_id              TEXT NOT NULL,
    package                TEXT NOT NULL,
    company_id             TEXT NOT NULL,
    assignee_kind          TEXT NOT NULL CHECK (assignee_kind IN ('boss', 'employee')),
    assigned_employee_id   TEXT NOT NULL,
    assignee_name          TEXT NOT NULL,
    task_id                TEXT,
    command                TEXT NOT NULL,
    command_sha256         TEXT NOT NULL,
    accept_licence         INTEGER NOT NULL CHECK (accept_licence IN (0, 1)),
    requested_by_user      TEXT NOT NULL,
    requested_by_session   TEXT NOT NULL,
    requested_at           TEXT NOT NULL,
    preapproval_expires_at TEXT NOT NULL,
    preapproval_used_at    TEXT,
    state                  TEXT NOT NULL CHECK (state IN ('waiting', 'installing', 'installed', 'failed')),
    exit_code              INTEGER,
    version                TEXT,
    error                  TEXT,
    details                TEXT,
    updated_at             TEXT NOT NULL,
    finished_at            TEXT,
    CHECK ((finished_at IS NULL) = (state IN ('waiting', 'installing')))
);
-- One open request per prerequisite, so a double click cannot start two installs.
CREATE UNIQUE INDEX idx_project_install_requests_open
    ON project_install_requests(prereq_id)
    WHERE state IN ('waiting', 'installing');
-- Pre-approval lookup when the employee's command reaches the gatekeeper.
CREATE INDEX idx_project_install_requests_preapproval
    ON project_install_requests(assigned_employee_id, command_sha256)
    WHERE preapproval_used_at IS NULL;
