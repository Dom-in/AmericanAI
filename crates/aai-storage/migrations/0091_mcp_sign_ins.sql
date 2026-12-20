-- Browser sign-ins (OAuth) to remote MCP servers (aai-mcp).
--
-- No token, client secret or authorisation code is ever stored here: those
-- live in the operating system's credential store under
-- "mcp.oauth.<server_id>". A restored backup therefore has the row but no
-- token, and the application asks the owner to sign in again.
CREATE TABLE mcp_sign_ins (
    server_id           TEXT PRIMARY KEY NOT NULL REFERENCES mcp_servers(id) ON DELETE CASCADE,
    server_url          TEXT NOT NULL,              -- the only address the tokens are sent to
    issuer              TEXT NOT NULL,              -- the sign-in service that issued them
    resource            TEXT NOT NULL,              -- RFC 8707 resource the tokens were asked for
    client_id           TEXT NOT NULL,              -- public; valid at this issuer only
    client_auth         TEXT NOT NULL CHECK (client_auth IN ('none', 'basic', 'post')),
    token_endpoint      TEXT NOT NULL,
    revocation_endpoint TEXT,
    scopes              TEXT NOT NULL,              -- JSON array: what was granted
    missing_scopes      TEXT NOT NULL DEFAULT '[]', -- JSON array: what the server asked for since
    expires_at          TEXT,                       -- of the access token; NULL when not stated
    ended               INTEGER NOT NULL DEFAULT 0 CHECK (ended IN (0, 1)),
    signed_in_by        TEXT NOT NULL,
    signed_in_at        TEXT NOT NULL
);
