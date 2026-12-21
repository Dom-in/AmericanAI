-- Updates posted to a Discord channel (aai-app update_posts).
--
-- One way: the app reads connected repositories on GitHub and its own tasks,
-- and posts short lines through a channel webhook the owner pasted. The
-- webhook's token is in the credential store, never here.
CREATE TABLE update_posts (
    id             TEXT PRIMARY KEY NOT NULL,
    name           TEXT NOT NULL,
    -- Discord's public id of the webhook. One connection per webhook.
    webhook_id     TEXT NOT NULL UNIQUE,
    enabled        INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    -- JSON array of event names.
    events         TEXT NOT NULL,
    -- Whose work events are posted; NULL = none are.
    company_id     TEXT REFERENCES companies(id) ON DELETE SET NULL,
    -- Work events before this instant are never posted.
    work_since     TEXT NOT NULL,
    -- Goes up with every change by the owner, so a check that was running
    -- meanwhile cannot save over it.
    revision       INTEGER NOT NULL DEFAULT 1,
    -- Nothing is sent before this time (Discord's rate limit, or back-off).
    blocked_until  TEXT,
    failures       INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    -- Discord refused the address; nothing is sent until the owner acts.
    refused        INTEGER NOT NULL DEFAULT 0 CHECK (refused IN (0, 1)),
    last_error     TEXT,
    last_posted_at TEXT,
    created_at     TEXT NOT NULL
);

CREATE TABLE update_post_repos (
    post_id            TEXT NOT NULL REFERENCES update_posts(id) ON DELETE CASCADE,
    repository_id      TEXT NOT NULL REFERENCES git_repositories(id) ON DELETE CASCADE,
    -- The owner's separate yes to post about it although it is private.
    private_ok         INTEGER NOT NULL DEFAULT 0 CHECK (private_ok IN (0, 1)),
    -- What GitHub said at the last check; NULL = not asked yet.
    is_private         INTEGER CHECK (is_private IN (0, 1)),
    -- JSON: position and ETag per list read, and the last result per check.
    position           TEXT NOT NULL DEFAULT '{}',
    next_check_at      TEXT,
    rate_limited_until TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
    last_error         TEXT,
    last_checked_at    TEXT,
    PRIMARY KEY (post_id, repository_id)
);
CREATE INDEX idx_update_post_repos_repo ON update_post_repos(repository_id);

-- Every update once, by its key: this is what keeps a restart from repeating.
CREATE TABLE update_post_items (
    post_id       TEXT NOT NULL REFERENCES update_posts(id) ON DELETE CASCADE,
    item_key      TEXT NOT NULL,
    repository_id TEXT REFERENCES git_repositories(id) ON DELETE CASCADE,
    event         TEXT NOT NULL,
    -- For the screen: "acme/widgets #12". Holds no title.
    label         TEXT NOT NULL,
    -- The finished line. Removed once the item is settled.
    body          TEXT,
    happened_at   TEXT NOT NULL,
    -- sending: handed to Discord, answer not seen yet. Never sent again.
    state         TEXT NOT NULL CHECK (state IN ('queued', 'sending', 'posted', 'skipped', 'unknown')),
    reason        TEXT,
    recorded_at   TEXT NOT NULL,
    PRIMARY KEY (post_id, item_key)
);
CREATE INDEX idx_update_post_items_state ON update_post_items(post_id, state, happened_at);
CREATE INDEX idx_update_post_items_recorded ON update_post_items(recorded_at);
