-- Saved test inputs per skill, and the tries made with them (aai-skills).
-- A test belongs to the package, not to one version: the same input is tried
-- again after an update or a restore. Removing the package removes both.

CREATE TABLE skill_tests (
    id         TEXT PRIMARY KEY NOT NULL,
    package_id TEXT NOT NULL REFERENCES skill_packages(id) ON DELETE CASCADE,
    skill_name TEXT NOT NULL,
    name       TEXT NOT NULL,
    input      TEXT NOT NULL,                 -- what the employee is asked to do
    expects    TEXT NOT NULL,                 -- [string] JSON: text a good answer contains
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_skill_tests_skill ON skill_tests(package_id, skill_name);

-- One try: an ordinary task given to an employee who has the skill. The
-- answer lives on the task; task and employee ids are opaque here.
CREATE TABLE skill_test_runs (
    id          TEXT PRIMARY KEY NOT NULL,
    test_id     TEXT NOT NULL REFERENCES skill_tests(id) ON DELETE CASCADE,
    version     TEXT NOT NULL,                -- installed version when the try was started
    task_id     TEXT NOT NULL,
    employee_id TEXT NOT NULL,
    expects     TEXT NOT NULL,                -- the expectations at that time
    verdict     TEXT,                         -- good | bad, said by a person; NULL until then
    created_at  TEXT NOT NULL
);
CREATE INDEX idx_skill_test_runs_test ON skill_test_runs(test_id, created_at);
