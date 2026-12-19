-- Review inbox: what the owner has looked at (crate aai-app, `review_inbox`; FG-06).
--
-- One row per signed-in user and inbox item ('approval:<id>' or
-- 'task:<id>'). `fingerprint` is the item's content hash as it was shown
-- (the held call's arguments and the run's file changes, or the task's runs,
-- hand-in and file changes). When the item's current fingerprint differs,
-- it changed after it was seen, and approving or completing it with the old
-- fingerprint is refused until it is looked at again. Nothing here grants or
-- decides anything: decisions still go through the approval and review paths
-- and their audit trail.

CREATE TABLE review_seen (
    user_id     TEXT NOT NULL,
    item_key    TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    seen_at     TEXT NOT NULL,
    PRIMARY KEY (user_id, item_key)
);
CREATE INDEX idx_review_seen_item ON review_seen(item_key);
CREATE INDEX idx_review_seen_at ON review_seen(seen_at);
