-- A company's hiring options: the agent profiles the owner added to it from
-- the Marketplace's Agents tab (aai-app `agents_market`).
--
-- `profile_id` is an aai-jobs profile: `builtin:<slug>`, or the
-- `custom:<uuid>` profile made from a marketplace package's agent file when
-- it was first added. For a package agent, `package_id`, `package_version`
-- and `content_path` say which approved file it came from, and
-- `content_hash` is that version's approved content hash.
-- `recommended_skills` and `tools_withheld` are JSON arrays, recorded when
-- the option was added so the owner sees what they agreed to.
-- Added and removed only by a signed-in owner or admin; both are audited.
CREATE TABLE company_hiring_options (
    company_id         TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    profile_id         TEXT NOT NULL,
    origin             TEXT NOT NULL CHECK (origin IN ('builtin', 'package')),
    package_id         TEXT,
    package_version    TEXT,
    content_path       TEXT,
    content_hash       TEXT,
    recommended_skills TEXT NOT NULL DEFAULT '[]',
    tools_withheld     TEXT NOT NULL DEFAULT '[]',
    added_by           TEXT NOT NULL,
    added_session      TEXT NOT NULL,
    added_at           TEXT NOT NULL,
    PRIMARY KEY (company_id, profile_id),
    CHECK (
        (origin = 'builtin' AND package_id IS NULL)
        OR (origin = 'package' AND package_id IS NOT NULL AND package_version IS NOT NULL
            AND content_path IS NOT NULL)
    )
);

CREATE INDEX company_hiring_options_profile ON company_hiring_options (profile_id);
