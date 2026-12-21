-- The owner can say a connected app works on this PC only. Off by default:
-- until then every tool of the app counts as going online.
ALTER TABLE mcp_servers ADD COLUMN this_pc_only INTEGER NOT NULL DEFAULT 0;
