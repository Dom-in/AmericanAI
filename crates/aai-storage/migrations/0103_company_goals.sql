-- Lasting company goals and what works towards them (aai-workforce
-- src/goals.rs). A goal outlives the projects and tasks linked to it; it is
-- never deleted by the app, only marked reached or dropped.
--
-- A project or a task is linked to at most one goal. A task without its own
-- link takes the nearest one above it (its parent tasks, then its project);
-- that is worked out when read and not stored.
--
-- A goal is a reason shown to the owner and to employees and nothing else:
-- no code reads it for permissions, grants, approvals, budgets or policy.
CREATE TABLE company_goals (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    title       TEXT NOT NULL,
    -- Why the goal matters, in the owner's words. May be empty.
    why         TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL CHECK (status IN ('active', 'paused', 'reached', 'dropped')),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX idx_company_goals_company ON company_goals(company_id);

CREATE TABLE goal_projects (
    project_id  TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    goal_id     TEXT NOT NULL REFERENCES company_goals(id) ON DELETE CASCADE,
    linked_at   TEXT NOT NULL
);
CREATE INDEX idx_goal_projects_goal ON goal_projects(goal_id);

CREATE TABLE goal_tasks (
    task_id     TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    goal_id     TEXT NOT NULL REFERENCES company_goals(id) ON DELETE CASCADE,
    linked_at   TEXT NOT NULL
);
CREATE INDEX idx_goal_tasks_goal ON goal_tasks(goal_id);
