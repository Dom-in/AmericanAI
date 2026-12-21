-- What deleting a company (0126) does to the repositories that are its own
-- (0127). In a file of its own because it needs the column of 0127.

-- They wait for the owner: no other company gets them unasked, neither the
-- only one left nor the first one made afterwards.
ALTER TABLE git_repositories
    ADD COLUMN owner_chooses_company INTEGER NOT NULL DEFAULT 0
        CHECK (owner_chooses_company IN (0, 1));

DROP TRIGGER git_repositories_last_company;
DROP TRIGGER git_repositories_first_company;
CREATE TRIGGER git_repositories_first_company AFTER INSERT ON companies
WHEN (SELECT COUNT(*) FROM companies) = 1
BEGIN
    UPDATE git_repositories SET company_id = NEW.id
    WHERE company_id IS NULL AND owner_chooses_company = 0;
END;

-- BEFORE: the foreign key empties company_id during the deletion. Whatever
-- was automatic there stays off until somebody turns it on again.
CREATE TRIGGER companies_release_repositories BEFORE DELETE ON companies
BEGIN
    UPDATE ci_watch_settings SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories WHERE company_id = OLD.id);
    UPDATE pr_comment_settings SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories WHERE company_id = OLD.id);
    UPDATE repo_sync_settings SET selected_for_agents = 0, keep_up_to_date = 0
    WHERE repository_id IN (SELECT id FROM git_repositories WHERE company_id = OLD.id);
    UPDATE git_issue_watches SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories WHERE company_id = OLD.id);
    UPDATE git_repositories SET owner_chooses_company = 1 WHERE company_id = OLD.id;
END;
