-- Why a held tool call was held by the check for secrets in outgoing data
-- (crate aai-tools, outgoing.rs): JSON with the kinds of secret and where the
-- call was going, never the secret. NULL for every other held call. When it
-- is set, `arguments` is stored with the secrets cut out; the operating
-- system's credential store keeps them until the decision.
ALTER TABLE tool_approvals ADD COLUMN outgoing TEXT;

-- Which held calls have a hidden part in the credential store. Written before
-- the credential store, deleted after it, so that nothing is left behind when
-- the request, its employee or its company is gone. No foreign key: the row
-- must outlive them.
CREATE TABLE held_secrets (
    approval_id TEXT PRIMARY KEY NOT NULL,
    created_at  TEXT NOT NULL
);
