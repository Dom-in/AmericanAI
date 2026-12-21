-- Why a held tool call was held by the check for secrets in outgoing data
-- (crate aai-tools, outgoing.rs): JSON with the kinds of secret and where the
-- call was going, never the secret. NULL for every other held call. When it
-- is set, `arguments` is stored with the secrets cut out; the operating
-- system's credential store keeps them until the decision.
ALTER TABLE tool_approvals ADD COLUMN outgoing TEXT;
