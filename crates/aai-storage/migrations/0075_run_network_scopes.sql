-- Network limits of runs that carry third-party package content (FG-13,
-- aai-workforce `net_scopes`).
--
-- The tool layer confines every network call of such a run to the hosts the
-- owner granted the run's third-party packages at install. The limit used to
-- live in memory only, so after a restart a run waiting for a person's
-- approval had none until its next activation. It is now recorded here.
--
-- Only the skills preparer writes a row, from the grants the owner approved
-- (`skill_approve` refuses network hosts from anyone but a person). Nothing
-- an agent can call writes here. Every change is written to the audit log.
-- At startup each row is narrowed to the packages' current grants, so a
-- revoked grant is never brought back; a row never widens what is allowed.
CREATE TABLE run_network_scopes (
    run_id        TEXT PRIMARY KEY NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    -- JSON object: third-party package id -> the hosts granted to it (may be empty).
    packages      TEXT NOT NULL,
    -- Set when the run's package content could not be determined: no host is allowed.
    closed_reason TEXT,
    recorded_at   TEXT NOT NULL
);
