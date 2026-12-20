//! Every statement the digest runs. All are read-only `SELECT`s, all are
//! bounded by a bound `LIMIT`, and all are served by indexes from
//! `crates/aai-storage/migrations` (checked by `tests/query_plans.rs`).
//!
//! The attention queries return one column shape so one reader maps them:
//! `id, title, detail, company_id, company_name, employee_id,
//! employee_name, since, tag, link_id`. `tag` is the kind-specific value
//! the urgency rule needs (risk, status, inbox reason, severity).
//!
//! Small tables (companies, conversations) are walked with `CROSS JOIN`,
//! which fixes the join order in SQLite, so the large side is always
//! reached through its index.

/// Company and employee names for an aliased row `x`.
macro_rules! names {
    ($x:literal) => {
        concat!(
            " LEFT JOIN companies c ON c.id = ",
            $x,
            ".company_id LEFT JOIN employees e ON e.id = ",
            $x,
            ".employee_id"
        )
    };
}

/// Message text of a JSON `status_reason`/`state` column, NULL when the
/// column is not valid JSON (json_extract would raise an error instead).
macro_rules! json_text {
    ($col:literal, $path:literal) => {
        concat!(
            "CASE WHEN json_valid(",
            $col,
            ") THEN json_extract(",
            $col,
            ", '",
            $path,
            "') END"
        )
    };
}

// ---- needs attention ----

/// Held tool calls, oldest first. idx_tool_approvals_status.
pub const ATTN_APPROVALS: &str = concat!(
    "SELECT a.id, a.summary AS title, a.tool AS detail, a.company_id, c.name AS company_name, ",
    "a.employee_id, e.name AS employee_name, a.created_at AS since, a.risk AS tag, a.id AS link_id ",
    "FROM tool_approvals a",
    names!("a"),
    " WHERE a.status = 'pending' ORDER BY a.created_at LIMIT ?"
);

/// Automation runs held for a decision, oldest first: the automation's name
/// and what is asked. idx_automation_runs_status.
pub const ATTN_AUTOMATIONS: &str = "SELECT g.id, w.name AS title, json_extract(q.approval, '$.prompt') AS detail, g.company_id, \
     c.name AS company_name, NULL AS employee_id, NULL AS employee_name, \
     COALESCE(json_extract(q.approval, '$.requested_at'), q.started_at) AS since, NULL AS tag, g.id AS link_id \
     FROM automation_runs g JOIN automation_step_runs q ON q.run_id = g.id AND q.step_id = g.current_step \
     JOIN automation_workflows w ON w.id = g.workflow_id LEFT JOIN companies c ON c.id = g.company_id \
     WHERE g.status = 'waiting_approval' ORDER BY g.created_at LIMIT ?";

/// A question waits only while its run can still read the answer (the same
/// rule as `QuestionStore::open`). Primary keys.
macro_rules! question_still_read {
    () => {
        " AND EXISTS (SELECT 1 FROM agent_runs r WHERE r.id = o.run_id AND r.status NOT IN ('completed', 'failed')) \
          AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = o.task_id AND t.status IN ('completed', 'cancelled', 'failed'))"
    };
}

/// Employees' questions waiting for an answer, oldest first.
/// idx_employee_questions_status.
pub const ATTN_QUESTIONS: &str = concat!(
    "SELECT o.id, o.question AS title, NULL AS detail, o.company_id, c.name AS company_name, ",
    "o.employee_id, e.name AS employee_name, o.asked_at AS since, o.status AS tag, o.id AS link_id ",
    "FROM employee_questions o",
    names!("o"),
    " WHERE o.status = 'open'",
    question_still_read!(),
    " ORDER BY o.asked_at LIMIT ?"
);

/// Plans waiting for approval or answers. idx_planner_sessions_company.
pub const ATTN_PLANS: &str = "SELECT s.id, s.objective AS title, NULL AS detail, s.company_id, c.name AS company_name, \
     NULL AS employee_id, NULL AS employee_name, s.updated_at AS since, s.status AS tag, s.id AS link_id \
     FROM companies c CROSS JOIN planner_sessions s \
     WHERE s.company_id = c.id AND s.status IN ('awaiting_approval', 'needs_answers') \
     ORDER BY s.updated_at LIMIT ?";

/// Delegations the assistant proposed and the owner has not decided.
/// idx_assistant_proposals_conversation.
pub const ATTN_PROPOSALS: &str = "SELECT p.id, v.title AS title, p.reason AS detail, NULL AS company_id, NULL AS company_name, \
     NULL AS employee_id, NULL AS employee_name, p.created_at AS since, p.reason AS tag, v.id AS link_id \
     FROM assistant_conversations v CROSS JOIN assistant_proposals p \
     WHERE p.conversation_id = v.id AND p.status = 'open' \
     ORDER BY p.created_at LIMIT ?";

/// The owner's unhandled inbox. idx_comms_inbox_recipient.
pub const ATTN_INBOX: &str = "SELECT CAST(i.id AS TEXT) AS id, m.body AS title, ch.name AS detail, ch.company_id, c.name AS company_name, \
     e.id AS employee_id, e.name AS employee_name, i.created_at AS since, i.reason AS tag, i.channel_id AS link_id \
     FROM comms_inbox i \
     JOIN comms_messages m ON m.id = i.message_id \
     JOIN comms_channels ch ON ch.id = i.channel_id \
     LEFT JOIN companies c ON c.id = ch.company_id \
     LEFT JOIN employees e ON m.author LIKE 'employee:%' AND e.id = substr(m.author, 10) \
     WHERE i.recipient = ? AND i.handled_at IS NULL ORDER BY i.id LIMIT ?";

/// Tasks in the given status (`reviewing`, `blocked`, `failed`).
/// idx_tasks_status_created.
pub const ATTN_TASKS: &str = concat!(
    "SELECT t.id, t.title, ",
    json_text!("t.status_reason", "$.message"),
    " AS detail, t.company_id, c.name AS company_name, t.assignee_id AS employee_id, e.name AS employee_name, ",
    "COALESCE(t.status_changed_at, t.updated_at) AS since, t.status AS tag, t.id AS link_id ",
    "FROM tasks t LEFT JOIN companies c ON c.id = t.company_id LEFT JOIN employees e ON e.id = t.assignee_id ",
    "WHERE t.status = ? ORDER BY t.created_at LIMIT ?"
);

macro_rules! run_select {
    () => {
        concat!(
            "SELECT r.id, r.objective AS title, ",
            json_text!("r.state", "$.status_reason"),
            " AS detail, r.company_id, c.name AS company_name, r.employee_id, e.name AS employee_name, ",
            "r.updated_at AS since, r.status AS tag, r.id AS link_id FROM agent_runs r",
            names!("r"),
        )
    };
}

/// Neither superseded by a later run of the same task nor about a task
/// that has since been completed or cancelled. idx_runs_task, primary key.
macro_rules! run_still_relevant {
    () => {
        " AND NOT EXISTS (SELECT 1 FROM agent_runs n WHERE n.task_id = r.task_id AND n.created_at > r.created_at) \
          AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = r.task_id AND t.status IN ('completed', 'cancelled'))"
    };
}

/// Runs that reported a blocker or have no usable model. These stay until
/// someone acts, so no time window. idx_runs_status.
pub const ATTN_RUNS_STUCK: &str = concat!(
    run_select!(),
    " WHERE r.status IN ('blocked', 'waiting_for_resources')",
    run_still_relevant!(),
    " ORDER BY r.updated_at LIMIT ?"
);

/// Runs that failed since `?` (the failure window). idx_runs_status.
pub const ATTN_RUNS_FAILED: &str = concat!(
    run_select!(),
    " WHERE r.status = 'failed' AND r.updated_at >= ?",
    run_still_relevant!(),
    " ORDER BY r.updated_at LIMIT ?"
);

/// Runs in a working status whose last checkpoint is older than `?`.
/// idx_runs_status.
pub const ATTN_RUNS_STALLED: &str = concat!(
    run_select!(),
    " WHERE r.status IN ('planning', 'researching', 'working', 'coding', 'testing', 'reviewing', \
      'switching_model', 'recovering') AND r.updated_at < ?",
    " ORDER BY r.updated_at LIMIT ?"
);

/// Unread, undismissed notifications, newest first.
/// idx_notifications_listing.
pub const ATTN_NOTIFICATIONS: &str = concat!(
    "SELECT n.id, n.title, n.body AS detail, n.company_id, c.name AS company_name, ",
    "n.employee_id, e.name AS employee_name, n.created_at AS since, CAST(n.severity AS TEXT) AS tag, ",
    "n.task_id AS link_id FROM notifications n",
    names!("n"),
    " WHERE n.dismissed_at IS NULL AND n.read_at IS NULL ",
    "ORDER BY (n.read_at IS NOT NULL), n.created_at DESC, n.id DESC LIMIT ?"
);

// ---- badges: grouped counts over a capped subquery ----
// Shape: company_id, company_name, employee_id, employee_name, employee_company_id, n.

macro_rules! badge_outer {
    ($inner:literal) => {
        concat!(
            "SELECT x.company_id, c.name AS company_name, x.employee_id, e.name AS employee_name, ",
            "e.company_id AS employee_company_id, COUNT(*) AS n FROM (",
            $inner,
            ") x LEFT JOIN companies c ON c.id = x.company_id LEFT JOIN employees e ON e.id = x.employee_id ",
            "GROUP BY x.company_id, x.employee_id"
        )
    };
}

pub const BADGE_APPROVALS: &str = badge_outer!(
    "SELECT company_id, employee_id FROM tool_approvals WHERE status = 'pending' LIMIT ?"
);

pub const BADGE_AUTOMATIONS: &str = badge_outer!(
    "SELECT company_id, NULL AS employee_id FROM automation_runs WHERE status = 'waiting_approval' LIMIT ?"
);

pub const BADGE_QUESTIONS: &str = concat!(
    "SELECT x.company_id, c.name AS company_name, x.employee_id, e.name AS employee_name, ",
    "e.company_id AS employee_company_id, COUNT(*) AS n FROM (",
    "SELECT o.company_id, o.employee_id FROM employee_questions o WHERE o.status = 'open'",
    question_still_read!(),
    " LIMIT ?) x LEFT JOIN companies c ON c.id = x.company_id LEFT JOIN employees e ON e.id = x.employee_id ",
    "GROUP BY x.company_id, x.employee_id"
);

pub const BADGE_REVIEWS: &str = badge_outer!(
    "SELECT company_id, assignee_id AS employee_id FROM tasks WHERE status = 'reviewing' LIMIT ?"
);

pub const BADGE_PLANS: &str = badge_outer!(
    "SELECT s.company_id, NULL AS employee_id FROM companies k CROSS JOIN planner_sessions s \
     WHERE s.company_id = k.id AND s.status IN ('awaiting_approval', 'needs_answers') LIMIT ?"
);

pub const BADGE_PROPOSALS: &str = badge_outer!(
    "SELECT NULL AS company_id, NULL AS employee_id FROM assistant_conversations v \
     CROSS JOIN assistant_proposals p WHERE p.conversation_id = v.id AND p.status = 'open' LIMIT ?"
);

pub const BADGE_INBOX: &str = badge_outer!(
    "SELECT ch.company_id, CASE WHEN m.author LIKE 'employee:%' THEN substr(m.author, 10) END AS employee_id \
     FROM (SELECT message_id, channel_id FROM comms_inbox WHERE recipient = ? AND handled_at IS NULL LIMIT ?) i \
     JOIN comms_messages m ON m.id = i.message_id JOIN comms_channels ch ON ch.id = i.channel_id"
);

pub const BADGE_NOTIFICATIONS: &str = badge_outer!(
    "SELECT company_id, NULL AS employee_id FROM notifications \
     WHERE read_at IS NULL AND dismissed_at IS NULL LIMIT ?"
);

// ---- today ----

/// Tasks completed in `[?, ?)`, newest first. idx_analytics_tasks_completed.
pub const TODAY_COMPLETED: &str = "SELECT t.id AS task_id, t.title, t.company_id, c.name AS company_name, \
     t.assignee_id AS employee_id, e.name AS employee_name, t.completed_at AS at \
     FROM tasks t LEFT JOIN companies c ON c.id = t.company_id LEFT JOIN employees e ON e.id = t.assignee_id \
     WHERE t.completed_at >= ? AND t.completed_at < ? AND t.status = 'completed' \
     ORDER BY t.completed_at DESC LIMIT ?";

/// Status changes into `?` within `[?, ?)`, newest first; a task can appear
/// more than once and is de-duplicated by the reader.
/// idx_analytics_task_history_to.
pub const TODAY_ENTERED: &str = concat!(
    "SELECT h.task_id, t.title, h.company_id, c.name AS company_name, t.assignee_id AS employee_id, ",
    "e.name AS employee_name, h.at, h.reason, h.failure_category ",
    "FROM task_status_history h LEFT JOIN tasks t ON t.id = h.task_id ",
    "LEFT JOIN companies c ON c.id = h.company_id LEFT JOIN employees e ON e.id = t.assignee_id ",
    "WHERE h.to_status = ? AND h.at >= ? AND h.at < ? ORDER BY h.at DESC LIMIT ?"
);

/// The owner's review decisions in `[?, ?)`: a task leaving `reviewing` or
/// `testing` for `completed` (accepted) or `in_progress` (sent back), by
/// the owner. idx_analytics_task_history_to.
pub const TODAY_REVIEWS: &str = concat!(
    "SELECT h.task_id, t.title, h.company_id, c.name AS company_name, t.assignee_id AS employee_id, ",
    "e.name AS employee_name, h.at, h.to_status, h.reason ",
    "FROM task_status_history h LEFT JOIN tasks t ON t.id = h.task_id ",
    "LEFT JOIN companies c ON c.id = h.company_id LEFT JOIN employees e ON e.id = t.assignee_id ",
    "WHERE h.to_status IN ('completed', 'in_progress') AND h.at >= ? AND h.at < ? ",
    "AND h.from_status IN ('reviewing', 'testing') AND ",
    json_text!("h.actor", "$.kind"),
    " = 'owner' ORDER BY h.at DESC LIMIT ?"
);

/// Runs that finished `failed` in `[?, ?)`, newest first. idx_runs_status.
pub const TODAY_RUN_FAILURES: &str = concat!(
    run_select!(),
    " WHERE r.status = 'failed' AND r.finished_at >= ? AND r.finished_at < ? ",
    "ORDER BY r.finished_at DESC LIMIT ?"
);

/// Recorded usage in `[?, ?)`, capped. idx_usage_at.
pub const TODAY_SPEND: &str = "SELECT COUNT(*) AS calls, COUNT(u.cost_usd) AS priced, \
     COALESCE(SUM(CASE WHEN u.success = 0 THEN 1 ELSE 0 END), 0) AS failed, \
     SUM(u.cost_usd) AS cost, SUM(u.input_tokens) AS input_tokens, SUM(u.output_tokens) AS output_tokens \
     FROM (SELECT cost_usd, success, input_tokens, output_tokens FROM model_usage \
           WHERE at >= ? AND at < ? LIMIT ?) u";

/// The same, per company of the employee that made the call.
pub const TODAY_SPEND_BY_COMPANY: &str = "SELECT e.company_id, c.name AS company_name, COUNT(*) AS calls, \
     COUNT(u.cost_usd) AS priced, COALESCE(SUM(CASE WHEN u.success = 0 THEN 1 ELSE 0 END), 0) AS failed, \
     SUM(u.cost_usd) AS cost, SUM(u.input_tokens) AS input_tokens, SUM(u.output_tokens) AS output_tokens \
     FROM (SELECT employee_id, cost_usd, success, input_tokens, output_tokens FROM model_usage \
           WHERE at >= ? AND at < ? LIMIT ?) u \
     LEFT JOIN employees e ON e.id = u.employee_id LEFT JOIN companies c ON c.id = e.company_id \
     GROUP BY e.company_id ORDER BY calls DESC, e.company_id";

/// Every statement, with a name, for the query-plan test.
pub const ALL: &[(&str, &str)] = &[
    ("ATTN_APPROVALS", ATTN_APPROVALS),
    ("ATTN_AUTOMATIONS", ATTN_AUTOMATIONS),
    ("ATTN_QUESTIONS", ATTN_QUESTIONS),
    ("ATTN_PLANS", ATTN_PLANS),
    ("ATTN_PROPOSALS", ATTN_PROPOSALS),
    ("ATTN_INBOX", ATTN_INBOX),
    ("ATTN_TASKS", ATTN_TASKS),
    ("ATTN_RUNS_STUCK", ATTN_RUNS_STUCK),
    ("ATTN_RUNS_FAILED", ATTN_RUNS_FAILED),
    ("ATTN_RUNS_STALLED", ATTN_RUNS_STALLED),
    ("ATTN_NOTIFICATIONS", ATTN_NOTIFICATIONS),
    ("BADGE_APPROVALS", BADGE_APPROVALS),
    ("BADGE_AUTOMATIONS", BADGE_AUTOMATIONS),
    ("BADGE_QUESTIONS", BADGE_QUESTIONS),
    ("BADGE_REVIEWS", BADGE_REVIEWS),
    ("BADGE_PLANS", BADGE_PLANS),
    ("BADGE_PROPOSALS", BADGE_PROPOSALS),
    ("BADGE_INBOX", BADGE_INBOX),
    ("BADGE_NOTIFICATIONS", BADGE_NOTIFICATIONS),
    ("TODAY_COMPLETED", TODAY_COMPLETED),
    ("TODAY_ENTERED", TODAY_ENTERED),
    ("TODAY_REVIEWS", TODAY_REVIEWS),
    ("TODAY_RUN_FAILURES", TODAY_RUN_FAILURES),
    ("TODAY_SPEND", TODAY_SPEND),
    ("TODAY_SPEND_BY_COMPANY", TODAY_SPEND_BY_COMPANY),
];
