-- Every connected repository has a company, and optionally a project of it.
--
-- Until now only the project could name the company, and nothing ever set the
-- project, so with two companies a repository belonged to nobody and no
-- employee could work in it.
--
-- The rules below live in the database, so every reader sees one answer:
--   * a repository in a project belongs to the project's company;
--   * with exactly one company, a repository without one gets it;
--   * with several, it stays empty until the owner chooses (never guessed).

ALTER TABLE git_repositories
    ADD COLUMN company_id TEXT REFERENCES companies(id) ON DELETE SET NULL;
CREATE INDEX idx_git_repositories_company ON git_repositories(company_id);

UPDATE git_repositories
SET company_id = (SELECT p.company_id FROM projects p WHERE p.id = git_repositories.project_id)
WHERE project_id IS NOT NULL;

UPDATE git_repositories
SET company_id = (SELECT id FROM companies)
WHERE company_id IS NULL AND (SELECT COUNT(*) FROM companies) = 1;

-- The project decides.
CREATE TRIGGER git_repositories_project_company_insert AFTER INSERT ON git_repositories
WHEN EXISTS (SELECT 1 FROM projects WHERE id = NEW.project_id)
BEGIN
    UPDATE git_repositories
    SET company_id = (SELECT company_id FROM projects WHERE id = NEW.project_id)
    WHERE id = NEW.id;
END;
CREATE TRIGGER git_repositories_project_company_update AFTER UPDATE OF project_id ON git_repositories
WHEN EXISTS (SELECT 1 FROM projects WHERE id = NEW.project_id)
BEGIN
    UPDATE git_repositories
    SET company_id = (SELECT company_id FROM projects WHERE id = NEW.project_id)
    WHERE id = NEW.id;
END;

-- A deleted project leaves its repositories with the company.
CREATE TRIGGER git_repositories_project_deleted AFTER DELETE ON projects
BEGIN
    UPDATE git_repositories SET project_id = NULL WHERE project_id = OLD.id;
END;

-- The only company there is.
CREATE TRIGGER git_repositories_only_company AFTER INSERT ON git_repositories
WHEN NEW.company_id IS NULL AND (SELECT COUNT(*) FROM companies) = 1
BEGIN
    UPDATE git_repositories SET company_id = (SELECT id FROM companies)
    WHERE id = NEW.id AND company_id IS NULL;
END;
CREATE TRIGGER git_repositories_first_company AFTER INSERT ON companies
WHEN (SELECT COUNT(*) FROM companies) = 1
BEGIN
    UPDATE git_repositories SET company_id = NEW.id WHERE company_id IS NULL;
END;
CREATE TRIGGER git_repositories_last_company AFTER DELETE ON companies
WHEN (SELECT COUNT(*) FROM companies) = 1
BEGIN
    UPDATE git_repositories SET company_id = (SELECT id FROM companies)
    WHERE company_id IS NULL;
END;
