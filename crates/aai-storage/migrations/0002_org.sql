-- Organisation subsystem additions (owned by the aai-org crate).

-- Track when an employee / department record last changed. Nullable because
-- SQLite cannot add a NOT NULL column without a constant default; readers fall
-- back to created_at when it is NULL.
ALTER TABLE employees ADD COLUMN updated_at TEXT;
UPDATE employees SET updated_at = created_at;

ALTER TABLE departments ADD COLUMN updated_at TEXT;
UPDATE departments SET updated_at = created_at;

CREATE INDEX idx_departments_company ON departments(company_id);

-- Hierarchy integrity backstop: at most one non-retired CEO per company, enforced
-- by the database even if two writers race past the application-level check.
CREATE UNIQUE INDEX idx_employees_one_active_ceo
    ON employees(company_id)
    WHERE role_kind = 'ceo' AND status <> 'retired';
