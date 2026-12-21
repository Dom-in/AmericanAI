-- "Allow for 24 hours" (aai-security::grants).
-- Such a grant is stored as kind 'standing', so everything that switches off or
-- takes back standing grants covers it too; the new column tells it apart.

ALTER TABLE security_grants ADD COLUMN ends_after_hours INTEGER
    CHECK (ends_after_hours IS NULL OR (kind = 'standing' AND ends_after_hours BETWEEN 1 AND 24));

-- The latest time the grant policy has seen, kept across restarts. When the
-- computer's clock is behind it, the clock was set back, and grants that end
-- after some hours are ended rather than made to last longer.
CREATE TABLE security_grant_clock (
    id        INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    latest_at TEXT NOT NULL
);
