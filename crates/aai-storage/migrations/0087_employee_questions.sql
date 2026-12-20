-- Questions an employee asks the owner (aai-workforce/src/questions).
--
-- The `owner.ask` tool stores a question with two to five choices, one of
-- them recommended, and the run waits for the answer. A question is not a
-- tool approval: it is never in `tool_approvals`, its answer is text for the
-- employee, and nothing here grants a permission, a budget or a held call.
-- There is no expiry: a question never answers itself.
CREATE TABLE employee_questions (
    id                 TEXT PRIMARY KEY NOT NULL,
    company_id         TEXT NOT NULL,
    employee_id        TEXT NOT NULL,
    task_id            TEXT NOT NULL,
    run_id             TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    question           TEXT NOT NULL,
    details            TEXT,
    -- JSON array of {"label", "detail"}, two to five entries.
    choices            TEXT NOT NULL,
    -- Index into `choices`, and why the employee recommends it.
    recommended        INTEGER NOT NULL,
    recommended_reason TEXT NOT NULL,
    asked_at           TEXT NOT NULL,
    -- open: waiting for the owner; answered: a choice, words or both;
    -- left_to_employee: the owner told the employee to decide.
    status             TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'answered', 'left_to_employee')),
    answer_choice      INTEGER,
    answer_text        TEXT,
    -- The verified person, as `user:<id>` (also in the audit trail).
    answered_by        TEXT,
    answered_at        TEXT,
    CHECK (status = 'open' OR (answered_by IS NOT NULL AND answered_at IS NOT NULL)),
    CHECK (status <> 'answered' OR answer_choice IS NOT NULL OR answer_text IS NOT NULL)
);
-- A run waits for one question at a time.
CREATE UNIQUE INDEX idx_employee_questions_open_run ON employee_questions(run_id) WHERE status = 'open';
CREATE INDEX idx_employee_questions_status ON employee_questions(status, asked_at);
CREATE INDEX idx_employee_questions_run ON employee_questions(run_id);
