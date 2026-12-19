-- The standing or run grant that let a tool call run without a person
-- (aai-tools gatekeeper; see aai-security/src/grants/WIRING.md). NULL when no
-- grant was used.
ALTER TABLE tool_audit ADD COLUMN grant_id TEXT;
