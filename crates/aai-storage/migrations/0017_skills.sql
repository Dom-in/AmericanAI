-- Skills and marketplace packages (aai-skills).
-- Ids are TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by Rust
-- types. Scope ids and caller ids are opaque ids owned by other subsystems;
-- they are deliberately not foreign keys.
--
-- Everything a package supplies (names, descriptions, manifests) is untrusted
-- third-party text. Nothing here is visible to an agent unless the package has
-- an approved active version.

-- One row per package id. `active_version` is the approved version agents are
-- served; NULL while the first version is still under review.
CREATE TABLE skill_packages (
    id               TEXT PRIMARY KEY NOT NULL,   -- manifest id, e.g. "acme.code-tools"
    name             TEXT NOT NULL,
    publisher        TEXT NOT NULL,               -- self-declared, unverified display text
    active_version   TEXT,
    previous_version TEXT,                        -- rollback target
    enabled          INTEGER NOT NULL DEFAULT 1,
    first_party      INTEGER NOT NULL DEFAULT 0,  -- shipped inside the application binary
    source_id        TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

-- One row per fetched version, with everything the reviewer was shown.
CREATE TABLE skill_package_versions (
    package_id      TEXT NOT NULL REFERENCES skill_packages(id) ON DELETE CASCADE,
    version         TEXT NOT NULL,                -- semver
    state           TEXT NOT NULL,                -- fetched | scanned | pending_review | approved | rejected | superseded | quarantined
    manifest        TEXT NOT NULL,                -- PackageManifest JSON (inferred for bare skill folders)
    inferred        INTEGER NOT NULL DEFAULT 0,   -- 1 when there was no manifest file
    origin          TEXT NOT NULL,                -- where the files came from (display only)
    install_dir     TEXT NOT NULL,                -- relative to the skills data directory
    content_hash    TEXT NOT NULL,                -- SHA-256 over the canonical file set
    files           TEXT NOT NULL,                -- [FileEntry] JSON: path, size, sha256, kind
    requested       TEXT NOT NULL,                -- Permissions JSON the package asks for
    granted         TEXT,                         -- Permissions JSON the user granted (subset of requested)
    approved_hash   TEXT,                         -- content hash the user approved
    approved_by     TEXT,
    approved_at     TEXT,
    scan            TEXT NOT NULL,                -- ScanReport JSON
    diff            TEXT,                         -- PackageDiff JSON against the version active at staging time
    signature       TEXT NOT NULL,                -- SignatureRecord JSON
    state_reason    TEXT,                         -- why rejected / quarantined
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (package_id, version)
);
CREATE INDEX idx_skill_package_versions_state ON skill_package_versions(state);

-- Skills contained in each version. The catalogue is served from these rows
-- (captured from the reviewed files), never from re-reading disk.
CREATE TABLE skills (
    package_id    TEXT NOT NULL,
    version       TEXT NOT NULL,
    name          TEXT NOT NULL,
    description   TEXT NOT NULL,
    rel_dir       TEXT NOT NULL,                  -- skill directory inside the package, forward slashes
    license       TEXT,
    compatibility TEXT,
    metadata      TEXT NOT NULL,                  -- {string: string} JSON
    allowed_tools TEXT NOT NULL,                  -- [string] JSON, as the skill asked
    body_tokens   INTEGER NOT NULL,               -- estimated size of the instructions
    PRIMARY KEY (package_id, version, name),
    FOREIGN KEY (package_id, version) REFERENCES skill_package_versions(package_id, version) ON DELETE CASCADE
);

-- A skill switched on or off for a scope. scope_id is '' for the global scope.
CREATE TABLE skill_assignments (
    package_id TEXT NOT NULL REFERENCES skill_packages(id) ON DELETE CASCADE,
    skill_name TEXT NOT NULL,
    scope_kind TEXT NOT NULL,                     -- global | company | department | employee
    scope_id   TEXT NOT NULL,
    enabled    INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (package_id, skill_name, scope_kind, scope_id)
);
CREATE INDEX idx_skill_assignments_scope ON skill_assignments(scope_kind, scope_id);

-- How often each caller loaded each skill.
CREATE TABLE skill_usage (
    package_id   TEXT NOT NULL REFERENCES skill_packages(id) ON DELETE CASCADE,
    skill_name   TEXT NOT NULL,
    caller_id    TEXT NOT NULL,
    load_count   INTEGER NOT NULL,
    last_used_at TEXT NOT NULL,
    PRIMARY KEY (package_id, skill_name, caller_id)
);

-- Places packages can come from.
CREATE TABLE skill_sources (
    id                TEXT PRIMARY KEY NOT NULL,
    name              TEXT NOT NULL,
    kind              TEXT NOT NULL,              -- local_folder | archive | git | http_index
    location          TEXT NOT NULL,              -- path or URL
    enabled           INTEGER NOT NULL DEFAULT 1,
    last_refreshed_at TEXT,
    last_error        TEXT,
    created_at        TEXT NOT NULL
);

-- What the last refresh of a source found. Untrusted listing data.
CREATE TABLE skill_source_packages (
    source_id   TEXT NOT NULL REFERENCES skill_sources(id) ON DELETE CASCADE,
    package_id  TEXT NOT NULL,
    version     TEXT NOT NULL,
    listing     TEXT NOT NULL,                    -- AvailablePackage JSON
    seen_at     TEXT NOT NULL,
    PRIMARY KEY (source_id, package_id, version)
);

-- Publisher keys the user chose to trust. A signature only counts as
-- "verified" when it checks out against one of these.
CREATE TABLE skill_trusted_publishers (
    public_key TEXT PRIMARY KEY NOT NULL,         -- lowercase hex Ed25519 public key
    name       TEXT NOT NULL,
    added_at   TEXT NOT NULL
);

-- Append-only record of every install-pipeline decision and integrity failure.
CREATE TABLE skill_audit (
    id         TEXT PRIMARY KEY NOT NULL,
    at         TEXT NOT NULL,
    action     TEXT NOT NULL,
    package_id TEXT,
    version    TEXT,
    detail     TEXT NOT NULL                      -- JSON
);
CREATE INDEX idx_skill_audit_package ON skill_audit(package_id, at);
