-- Bridge: a paired device is trusted only after the owner compared the check
-- number on both screens. Until confirmed_at is set the peer is allowed
-- nothing, and the record is removed after a few minutes.
ALTER TABLE bridge_peers ADD COLUMN confirmed_at TEXT;
-- On a node: where to reach its hub (ip:port). The hub's key stays pinned, so
-- a wrong address can never lead to another computer being trusted.
ALTER TABLE bridge_peers ADD COLUMN address TEXT;
