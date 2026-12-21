-- The last check of what a git account's token reaches and may do
-- (`aai_git::service::AccountAccess` as JSON, with its time; never the token).
-- Checking sends requests to GitHub, so the result is kept and shown again.
-- NULL: not checked since the token was stored.
ALTER TABLE git_accounts ADD COLUMN access_json TEXT;

-- Commit statuses of the head commit, beside its check runs.
ALTER TABLE ci_watch_prs ADD COLUMN statuses_etag TEXT;
ALTER TABLE ci_watch_prs ADD COLUMN statuses_json TEXT NOT NULL DEFAULT '[]';
-- 1: nothing that could be read failed, but GitHub refused part of the
-- results. `ci_state` is then 'unknown', never 'passed'.
ALTER TABLE ci_watch_prs ADD COLUMN partly_read INTEGER NOT NULL DEFAULT 0 CHECK (partly_read IN (0, 1));
