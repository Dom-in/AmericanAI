-- Deleting a company erases it (aai-app company_delete).
--
-- Erased, not hidden: once the rows are gone no list, count, search, timer or
-- webhook can find them, whoever wrote the query, and the foreign keys refuse
-- anything that tries to add to the company afterwards. What must outlive it
-- is copied here first, in the same transaction.
--
-- Most tables follow through ON DELETE CASCADE, and 0023 and 0096 clean the
-- communication, memory and file lists. The trigger below does the tables
-- that name the company, or something in it, by id only. A new table with
-- such a column must cascade, be added here in a later migration, or be a
-- record that stays; the test `every_table_is_accounted_for` in aai-app
-- fails until one of the three is true.

-- What is still known about a deleted company: its name for the audit trail,
-- and its recorded use of AI models.
CREATE TABLE deleted_companies (
    id                 TEXT PRIMARY KEY NOT NULL,
    name               TEXT NOT NULL,
    deleted_at         TEXT NOT NULL,
    deleted_by         TEXT NOT NULL,               -- user id
    employees          INTEGER NOT NULL,
    tasks              INTEGER NOT NULL,
    -- Sums of its model_usage rows, which stay where they are.
    requests           INTEGER NOT NULL,
    input_tokens       INTEGER NOT NULL,
    output_tokens      INTEGER NOT NULL,
    known_cost_usd     REAL NOT NULL,
    unpriced_requests  INTEGER NOT NULL,            -- successful, price unknown
    -- Work through an agent app on this PC. Its rows belong to the runs and
    -- replies that go, so these sums are what remains of them. The dollar
    -- figure is the app's own estimate, not a bill.
    app_launches       INTEGER NOT NULL,
    app_input_tokens   INTEGER NOT NULL,
    app_output_tokens  INTEGER NOT NULL,
    app_estimate_usd   REAL,
    -- What still has to be removed outside the database (credentials, app
    -- connections), as JSON; NULL when done. Tried again until it is.
    cleanup            TEXT
);

-- Whose the ids are that the audit trail and model_usage still name.
CREATE TABLE deleted_company_refs (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES deleted_companies(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('employee', 'task')),
    name        TEXT                                -- employees only
);
CREATE INDEX idx_deleted_company_refs_company ON deleted_company_refs(company_id);

CREATE TRIGGER companies_cleanup_rest BEFORE DELETE ON companies
BEGIN
    -- Held calls, questions, plans, notes to runs. Buttons sent to the
    -- owner's phone die with what they would decide.
    DELETE FROM owner_link_tokens WHERE approval_id IN (
        SELECT id FROM tool_approvals WHERE company_id = OLD.id
            OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM owner_link_outbox WHERE approval_id IN (
        SELECT id FROM tool_approvals WHERE company_id = OLD.id
            OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM tool_approvals WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM employee_questions WHERE company_id = OLD.id;
    DELETE FROM external_agent_approvals WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM task_plans WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM owner_notes WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM plan_first_rules
    WHERE (scope = 'company' AND scope_id = OLD.id)
       OR (scope = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = OLD.id))
       OR (scope = 'task' AND scope_id IN (SELECT id FROM tasks WHERE company_id = OLD.id));
    DELETE FROM planner_applied_items
    WHERE scope_id IN (SELECT id FROM planner_sessions WHERE company_id = OLD.id)
       OR scope_id IN (SELECT id FROM planner_replans WHERE company_id = OLD.id);

    -- What employees were allowed. The audit trail keeps who allowed it.
    DELETE FROM security_grants WHERE company_id = OLD.id;
    DELETE FROM security_grant_approvals WHERE company_id = OLD.id;
    DELETE FROM security_grant_settings WHERE company_id = OLD.id;
    DELETE FROM security_grant_ended_runs
    WHERE run_id IN (SELECT id FROM agent_runs WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM security_user_companies WHERE company_id = OLD.id;
    DELETE FROM analysis_authorisations WHERE company_id = OLD.id;
    DELETE FROM project_install_requests WHERE company_id = OLD.id;
    DELETE FROM browser_domain_rules
    WHERE (scope_kind = 'company' AND scope_id = OLD.id)
       OR (scope_kind = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM skill_assignments
    WHERE (scope_kind = 'company' AND scope_id = OLD.id)
       OR (scope_kind = 'department' AND scope_id IN (SELECT id FROM departments WHERE company_id = OLD.id))
       OR (scope_kind = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM skill_proposals WHERE company_id = OLD.id;
    DELETE FROM skill_usage WHERE caller_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM skill_test_runs WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM staffing_overrides WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM staffing_boss_proposals WHERE company_id = OLD.id;
    DELETE FROM memory_lesson_occurrences
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);

    -- Research, reports, test results and chat answers.
    DELETE FROM browser_sessions WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    DELETE FROM research_notebooks WHERE company_id = OLD.id;
    DELETE FROM analytics_report_snapshots WHERE company_id = OLD.id
        OR definition_id IN (SELECT id FROM analytics_report_definitions WHERE company_id = OLD.id);
    DELETE FROM analytics_report_definitions WHERE company_id = OLD.id;
    DELETE FROM bug_retests
    WHERE run_id IN (SELECT id FROM test_runs
            WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
               OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
               OR project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    DELETE FROM bug_reports
    WHERE run_id IN (SELECT id FROM test_runs
            WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
               OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
               OR project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    DELETE FROM test_runs
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
       OR project_id IN (SELECT id FROM projects WHERE company_id = OLD.id);
    DELETE FROM test_scenarios WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id);
    DELETE FROM chat_deliveries WHERE company_id = OLD.id;
    DELETE FROM chat_replies WHERE company_id = OLD.id;
    DELETE FROM discord_asks WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
    UPDATE discord_people SET talking_to = NULL
    WHERE talking_to IN (SELECT id FROM employees WHERE company_id = OLD.id);

    -- Work handed to another device carries the task's text. A device that
    -- still reports on it finds no lease and is refused.
    DELETE FROM bridge_tasks WHERE task_id IN (SELECT bridge_task_id FROM bridge_offloads
        WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id));
    DELETE FROM bridge_offloads WHERE task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);

    -- Repositories are the owner's and stay connected. What the company's
    -- people had going on them ends: no failing check, comment or conflict
    -- of theirs is looked at again. One that belonged to a project of the
    -- company keeps its connection with everything automatic off.
    DELETE FROM ci_watch_prs
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR source_task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM git_issue_claims
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM repo_sync_branch_assignments
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM repo_sync_rebase_tasks
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    DELETE FROM repo_sync_approvals
    WHERE status = 'pending' AND json_valid(subject)
      AND json_extract(subject, '$.employee_id') IN (SELECT id FROM employees WHERE company_id = OLD.id);
    UPDATE ci_watch_settings SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories
        WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    UPDATE pr_comment_settings SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories
        WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    UPDATE repo_sync_settings SET selected_for_agents = 0, keep_up_to_date = 0
    WHERE repository_id IN (SELECT id FROM git_repositories
        WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    UPDATE git_issue_watches SET enabled = 0
    WHERE repository_id IN (SELECT id FROM git_repositories
        WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id));
    UPDATE git_repositories SET project_id = NULL
    WHERE project_id IN (SELECT id FROM projects WHERE company_id = OLD.id);

    -- A branch with nobody's name on it counts as the owner's own (aai-reposync
    -- never rewrites or pushes it, aai-ciwatch never watches its pull request).
    -- The branches and the folders themselves are not touched.
    UPDATE git_trace SET employee_id = NULL, task_id = NULL
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);
    UPDATE git_worktrees SET employee_id = NULL, task_id = NULL
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);

    -- Its news is not posted to Discord any more. A connection that also
    -- posts about repositories goes on with those.
    DELETE FROM update_post_items
    WHERE state = 'queued' AND repository_id IS NULL
      AND post_id IN (SELECT id FROM update_posts WHERE company_id = OLD.id);
    DELETE FROM update_posts
    WHERE company_id = OLD.id AND NOT EXISTS (SELECT 1 FROM update_post_repos r WHERE r.post_id = update_posts.id);

    -- Its own automations cascade. One without a company that names this one,
    -- or someone or something in it, is switched off: it could only fail.
    UPDATE automation_workflows SET enabled = 0
    WHERE company_id IS NULL AND enabled = 1
      AND (instr(definition, OLD.id) > 0
           OR EXISTS (SELECT 1 FROM employees x WHERE x.company_id = OLD.id AND instr(automation_workflows.definition, x.id) > 0)
           OR EXISTS (SELECT 1 FROM departments x WHERE x.company_id = OLD.id AND instr(automation_workflows.definition, x.id) > 0)
           OR EXISTS (SELECT 1 FROM projects x WHERE x.company_id = OLD.id AND instr(automation_workflows.definition, x.id) > 0)
           OR EXISTS (SELECT 1 FROM tasks x WHERE x.company_id = OLD.id AND instr(automation_workflows.definition, x.id) > 0));

    -- Settings kept under a key that names them: stopped companies, trusted
    -- repositories, an employee's agent app, a planned task's hold.
    DELETE FROM settings
    WHERE instr(key, OLD.id) > 0
       OR EXISTS (SELECT 1 FROM employees x WHERE x.company_id = OLD.id AND instr(settings.key, x.id) > 0)
       OR EXISTS (SELECT 1 FROM tasks x WHERE x.company_id = OLD.id AND instr(settings.key, x.id) > 0);

    -- Runs last: the statements above find things through them. Their
    -- messages, tool calls and snapshots of files go with them. The files
    -- themselves are not touched.
    DELETE FROM undo_runs
    WHERE run_id IN (SELECT id FROM agent_runs WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id));
    DELETE FROM agent_runs WHERE company_id = OLD.id
        OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);
END;
