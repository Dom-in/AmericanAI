-- AmericanAI foundation schema.
-- Ids are UUIDv7 stored as TEXT; timestamps are RFC3339 TEXT (UTC).
-- JSON columns hold structured, schema-versioned documents owned by Rust types.

CREATE TABLE settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Durable activity / audit log. Append-only.
CREATE TABLE events (
    id      TEXT PRIMARY KEY NOT NULL,
    kind    TEXT NOT NULL,
    at      TEXT NOT NULL,
    summary TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT 'null'
);
CREATE INDEX idx_events_at ON events(at DESC);
CREATE INDEX idx_events_kind ON events(kind);

CREATE TABLE companies (
    id           TEXT PRIMARY KEY NOT NULL,
    name         TEXT NOT NULL,
    description  TEXT NOT NULL DEFAULT '',
    mission      TEXT NOT NULL DEFAULT '',
    monthly_budget_usd REAL,
    policy       TEXT NOT NULL DEFAULT '{}',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE departments (
    id            TEXT PRIMARY KEY NOT NULL,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    parent_id     TEXT REFERENCES departments(id) ON DELETE SET NULL,
    name          TEXT NOT NULL,
    description   TEXT NOT NULL DEFAULT '',
    head_id       TEXT,
    created_at    TEXT NOT NULL,
    UNIQUE (company_id, name)
);

CREATE TABLE employees (
    id              TEXT PRIMARY KEY NOT NULL,
    company_id      TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    department_id   TEXT REFERENCES departments(id) ON DELETE SET NULL,
    manager_id      TEXT REFERENCES employees(id) ON DELETE SET NULL,
    name            TEXT NOT NULL,
    title           TEXT NOT NULL,
    role_kind       TEXT NOT NULL,          -- ceo | director | manager | specialist
    description     TEXT NOT NULL DEFAULT '',
    profile         TEXT NOT NULL DEFAULT '{}',   -- personality, skills, tools, model policy
    status          TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    last_active_at  TEXT
);
CREATE INDEX idx_employees_company ON employees(company_id);
CREATE INDEX idx_employees_department ON employees(department_id);
CREATE INDEX idx_employees_manager ON employees(manager_id);

CREATE TABLE projects (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    objectives  TEXT NOT NULL DEFAULT '[]',
    status      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX idx_projects_company ON projects(company_id);

CREATE TABLE tasks (
    id             TEXT PRIMARY KEY NOT NULL,
    company_id     TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    project_id     TEXT REFERENCES projects(id) ON DELETE CASCADE,
    parent_id      TEXT REFERENCES tasks(id) ON DELETE CASCADE,
    department_id  TEXT REFERENCES departments(id) ON DELETE SET NULL,
    assignee_id    TEXT REFERENCES employees(id) ON DELETE SET NULL,
    title          TEXT NOT NULL,
    description    TEXT NOT NULL DEFAULT '',
    priority       TEXT NOT NULL,
    status         TEXT NOT NULL,
    spec           TEXT NOT NULL DEFAULT '{}',   -- acceptance criteria, required skills/capabilities, budget
    result         TEXT,                          -- deliverables + completion evidence
    deadline       TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    completed_at   TEXT
);
CREATE INDEX idx_tasks_company_status ON tasks(company_id, status);
CREATE INDEX idx_tasks_project ON tasks(project_id);
CREATE INDEX idx_tasks_assignee ON tasks(assignee_id);

CREATE TABLE task_dependencies (
    task_id        TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    depends_on_id  TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, depends_on_id),
    CHECK (task_id <> depends_on_id)
);
CREATE INDEX idx_task_deps_reverse ON task_dependencies(depends_on_id);

-- AI provider accounts. Secrets are NOT stored here: `secret_ref` names an
-- entry in the OS credential store (Windows Credential Manager).
CREATE TABLE provider_accounts (
    id                 TEXT PRIMARY KEY NOT NULL,
    provider           TEXT NOT NULL,
    display_name       TEXT NOT NULL,
    auth_method        TEXT NOT NULL,     -- api_key | none | oauth
    base_url           TEXT,
    secret_ref         TEXT,
    account_group      TEXT,
    priority           INTEGER NOT NULL DEFAULT 100,
    enabled            INTEGER NOT NULL DEFAULT 1,
    monthly_limit_usd  REAL,
    health             TEXT NOT NULL DEFAULT '{}',
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);

-- Models discovered from accounts (live registry). Never hardcoded.
CREATE TABLE models (
    account_id        TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
    model_id          TEXT NOT NULL,
    display_name      TEXT NOT NULL,
    info              TEXT NOT NULL DEFAULT '{}',   -- capabilities, context, pricing (with provenance)
    overrides         TEXT NOT NULL DEFAULT '{}',   -- user overrides, applied on top of info
    available         INTEGER NOT NULL DEFAULT 1,
    discovered_at     TEXT NOT NULL,
    last_verified_at  TEXT,
    PRIMARY KEY (account_id, model_id)
);

-- One row per model request actually made. Source of all usage/cost analytics.
CREATE TABLE model_usage (
    id              TEXT PRIMARY KEY NOT NULL,
    at              TEXT NOT NULL,
    account_id      TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    employee_id     TEXT,
    task_id         TEXT,
    purpose         TEXT,
    input_tokens    INTEGER,
    output_tokens   INTEGER,
    cost_usd        REAL,             -- NULL when pricing unknown: never guessed
    latency_ms      INTEGER NOT NULL,
    success         INTEGER NOT NULL,
    error_kind      TEXT,
    error_message   TEXT
);
CREATE INDEX idx_usage_at ON model_usage(at DESC);
CREATE INDEX idx_usage_account ON model_usage(account_id, at DESC);
CREATE INDEX idx_usage_model ON model_usage(model_id);
