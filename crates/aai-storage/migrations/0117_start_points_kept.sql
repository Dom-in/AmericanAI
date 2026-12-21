-- Start points (0101) outlive the repository record they were read for:
-- when a repository's account is removed its record goes (by cascade), but
-- a start point the app read from the host for that clone stays, so
-- reconnecting the same clone without an account starts from it and not
-- from a branch a work folder may have moved. `repo_root` is the clone's
-- folder, normalised as `git_worktrees.repo_root` is.
CREATE TABLE git_start_points_kept (
    repository_id TEXT NOT NULL,
    repo_root     TEXT,
    branch        TEXT NOT NULL,
    commit_id     TEXT NOT NULL,
    source        TEXT NOT NULL CHECK (source IN ('remote', 'local')),
    recorded_at   TEXT NOT NULL,
    PRIMARY KEY (repository_id, branch)
);
INSERT INTO git_start_points_kept (repository_id, repo_root, branch, commit_id, source, recorded_at)
    SELECT repository_id, NULL, branch, commit_id, source, recorded_at FROM git_start_points;
DROP TABLE git_start_points;
ALTER TABLE git_start_points_kept RENAME TO git_start_points;
CREATE INDEX git_start_points_by_root ON git_start_points (repo_root, branch);
