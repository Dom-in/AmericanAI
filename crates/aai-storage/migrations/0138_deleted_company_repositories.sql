-- What deleting a company (0126) does to the repositories that are its own
-- (0127) and to its work for a linked computer (0136). In a file of its own
-- because it needs what those made.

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
    -- Prepared pull requests are its employees' words, waiting for a click.
    -- One that was opened stays on the host, and in git_trace.
    DELETE FROM git_proposals
    WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
       OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    UPDATE git_repositories SET owner_chooses_company = 1 WHERE company_id = OLD.id;
END;

-- The company that works for a linked computer (aai-app bridge/work). The
-- text of what it was sent goes, also of what still waits for a yes and has
-- no task yet: a request whose row is gone ends as stopped by the owner. So
-- do the terms, which name the company. The folder is the owner's; no file
-- is touched here.
CREATE TRIGGER companies_release_bridge_work BEFORE DELETE ON companies
BEGIN
    DELETE FROM notifications WHERE dedupe_key IN (
        SELECT 'bridge_request:' || lease_id FROM bridge_requests
        WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
           OR (task_id IS NULL AND EXISTS (SELECT 1 FROM settings
                WHERE key = 'bridge_work' AND json_valid(value)
                  AND json_extract(value, '$.company') = OLD.id)));
    DELETE FROM bridge_requests
    WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
       OR (task_id IS NULL AND EXISTS (SELECT 1 FROM settings
            WHERE key = 'bridge_work' AND json_valid(value)
              AND json_extract(value, '$.company') = OLD.id));
    DELETE FROM settings
    WHERE key = 'bridge_work' AND json_valid(value)
      AND json_extract(value, '$.company') = OLD.id;
END;

-- "Open pull requests by itself" (0128) was allowed for one company's work.
-- It ends when the repository leaves that company, whichever way: the owner
-- moves it, its project does, or the company is deleted.
CREATE TRIGGER git_repositories_company_left AFTER UPDATE OF company_id ON git_repositories
WHEN OLD.company_id IS NOT NULL AND NEW.company_id IS NOT OLD.company_id
BEGIN
    UPDATE git_finish_choices SET mode = 'manual' WHERE repository_id = NEW.id;
    UPDATE git_repositories SET pr_mode = 'manual' WHERE id = NEW.id;
END;
