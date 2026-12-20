-- "ChatGPT plan" accounts (Sign in with ChatGPT). No token is stored here:
-- tokens are only in the operating system's credential store.
CREATE TABLE chatgpt_plan_accounts (
    account_id      TEXT PRIMARY KEY NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
    client_id       TEXT NOT NULL,               -- issued by OpenAI to this app for this user; not a secret
    subject         TEXT NOT NULL,               -- verified account identity
    email           TEXT,                        -- shown so the owner recognises the account
    scopes          TEXT NOT NULL DEFAULT '[]',
    background_use  INTEGER NOT NULL DEFAULT 0,  -- owner allowed employees to use it on their own
    welcome_seen    INTEGER NOT NULL DEFAULT 0,
    connected_at    TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (client_id, subject)
);
