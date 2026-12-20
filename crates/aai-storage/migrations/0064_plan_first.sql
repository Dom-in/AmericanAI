-- Plan, then approve, then execute (aai-workforce/src/plan_gate).
--
-- When plan-first applies to a task, its employee may only read until a
-- person has approved its plan. The plan is submitted with the `plan.submit`
-- tool, which is always held in `tool_approvals`; the decision goes through
-- the normal approval flow (verified human, audited).

-- The option, per company, per employee or per task. The most specific one
-- that exists applies (task, then employee, then company). No row anywhere
-- means plan-first is off.
CREATE TABLE plan_first_rules (
    scope       TEXT NOT NULL CHECK (scope IN ('company', 'employee', 'task')),
    scope_id    TEXT NOT NULL,
    -- off: never; always: every task; large: tasks with estimated effort at
    -- or above min_effort, and critical-priority tasks.
    mode        TEXT NOT NULL CHECK (mode IN ('off', 'always', 'large')),
    min_effort  REAL,
    updated_by  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (scope, scope_id)
);

-- One row per held plan.submit call: the owner's edit (if any) before
-- approving, and the plan as approved once the approved call has run.
CREATE TABLE task_plans (
    approval_id    TEXT PRIMARY KEY,
    task_id        TEXT NOT NULL,
    run_id         TEXT NOT NULL,
    edited         TEXT,
    edited_by      TEXT,
    edited_at      TEXT,
    approved_text  TEXT,
    approved_at    TEXT
);
CREATE INDEX task_plans_task ON task_plans (task_id);
