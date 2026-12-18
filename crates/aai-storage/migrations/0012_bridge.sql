-- AmericanAI Bridge (aai-bridge): paired devices, grants, leased remote tasks.
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC, fixed micros format so
-- they compare lexicographically), JSON columns are owned by Rust types.
-- task_id is owned by aai-tasks and deliberately not a foreign key.
-- No private key and no pairing secret is ever stored in these tables.

-- This installation's own identity (public half). Single row.
CREATE TABLE bridge_local_device (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    device_id  TEXT NOT NULL,
    name       TEXT NOT NULL,
    public_key TEXT NOT NULL,              -- hex; the private key lives in the OS credential store
    created_at TEXT NOT NULL
);

-- Devices this installation is paired with.
-- role = what the PEER is to us: 'node' (we are its hub) or 'hub' (we are its node).
CREATE TABLE bridge_peers (
    device_id    TEXT PRIMARY KEY NOT NULL,
    public_key   TEXT NOT NULL UNIQUE,     -- pinned static key, hex
    name         TEXT NOT NULL,
    role         TEXT NOT NULL,            -- node | hub
    status       TEXT NOT NULL,            -- active | revoked
    grants       TEXT NOT NULL,            -- GrantSet JSON: what WE allow this peer to ask of us
    online       INTEGER NOT NULL DEFAULT 0,
    paired_at    TEXT NOT NULL,
    revoked_at   TEXT,
    last_seen_at TEXT,
    models       TEXT NOT NULL DEFAULT '[]', -- opaque model descriptors advertised by the peer
    resources    TEXT,                     -- latest ResourceSnapshot JSON
    resources_at TEXT
);
CREATE INDEX idx_bridge_peers_role ON bridge_peers(role, status);

-- Short history of resource snapshots per device, pruned by the hub.
CREATE TABLE bridge_resource_history (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL REFERENCES bridge_peers(device_id) ON DELETE CASCADE,
    at        TEXT NOT NULL,
    snapshot  TEXT NOT NULL
);
CREATE INDEX idx_bridge_resource_history_device ON bridge_resource_history(device_id, id);

-- Hub side: work handed to the Bridge. fencing_token is the last token issued
-- for the task; it only ever grows.
CREATE TABLE bridge_tasks (
    task_id        TEXT PRIMARY KEY NOT NULL,
    state          TEXT NOT NULL,          -- pending | leased | completed | failed | cancelled
    payload        TEXT NOT NULL,          -- opaque JSON for the node's TaskExecutor
    requirements   TEXT NOT NULL,          -- Requirements JSON
    policy         TEXT NOT NULL,          -- wait | reassign
    ttl_ms         INTEGER NOT NULL,       -- lease renewal window (policy reassign)
    grace_ms       INTEGER NOT NULL,       -- extra time before an unrenewed lease is reassigned
    auto_assign    INTEGER NOT NULL DEFAULT 1,
    fencing_token  INTEGER NOT NULL DEFAULT 0,
    outcome        TEXT,                   -- TaskOutcome JSON of the accepted result
    completed_by   TEXT,                   -- device whose result was accepted
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_bridge_tasks_state ON bridge_tasks(state, created_at);

-- Hub side: every lease ever issued. At most one lease per task is live.
CREATE TABLE bridge_leases (
    lease_id      TEXT PRIMARY KEY NOT NULL,
    task_id       TEXT NOT NULL REFERENCES bridge_tasks(task_id) ON DELETE CASCADE,
    device_id     TEXT NOT NULL,
    fencing_token INTEGER NOT NULL,
    state         TEXT NOT NULL,           -- offered | active | completed | failed | canceled | declined | expired | revoked | released
    expires_at    TEXT,                    -- NULL: no time expiry (policy wait)
    renew_ms      INTEGER,                 -- ttl + grace added on every renewal; NULL with policy wait
    status        TEXT,                    -- last status reported by the node
    progress      REAL,                    -- last progress fraction reported by the node
    end_reason    TEXT,
    offered_at    TEXT NOT NULL,
    accepted_at   TEXT,
    ended_at      TEXT,
    UNIQUE (task_id, fencing_token)
);
-- The core invariant, enforced by the database: one live lease per task.
CREATE UNIQUE INDEX idx_bridge_leases_one_live ON bridge_leases(task_id) WHERE state IN ('offered', 'active');
CREATE INDEX idx_bridge_leases_device ON bridge_leases(device_id, state);
CREATE INDEX idx_bridge_leases_expiry ON bridge_leases(expires_at) WHERE state IN ('offered', 'active');

-- Node side: leases this device accepted, so they survive a restart.
CREATE TABLE bridge_held_leases (
    lease_id       TEXT PRIMARY KEY NOT NULL,
    task_id        TEXT NOT NULL,
    hub_device_id  TEXT NOT NULL,
    fencing_token  INTEGER NOT NULL,
    ttl_ms         INTEGER,                -- NULL: no time expiry
    requirements   TEXT NOT NULL,
    payload        TEXT NOT NULL,
    state          TEXT NOT NULL,          -- running | finished
    outcome        TEXT,                   -- TaskOutcome JSON once finished, kept until the hub acknowledges
    local_deadline TEXT,                   -- this node's own view of the lease expiry
    accepted_at    TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

-- Audit trail of security-relevant Bridge decisions.
CREATE TABLE bridge_audit (
    id        TEXT PRIMARY KEY NOT NULL,
    at        TEXT NOT NULL,
    device_id TEXT,                        -- peer concerned, if known
    action    TEXT NOT NULL,               -- e.g. pairing_succeeded, request_refused, lease_expired
    outcome   TEXT NOT NULL,               -- allowed | denied | info
    detail    TEXT NOT NULL                -- JSON
);
CREATE INDEX idx_bridge_audit_at ON bridge_audit(at);
CREATE INDEX idx_bridge_audit_device ON bridge_audit(device_id, at);
