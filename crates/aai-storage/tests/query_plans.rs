//! The hot queries must keep using indexes on a busy database.
//!
//! Each case copies a query's SQL text from the crate that runs it (the
//! source file and line are noted, so drift is visible) and checks its
//! `EXPLAIN QUERY PLAN`:
//!
//! - no plain `SCAN <table>` of a table that grows with the workforce
//!   (tasks, history, events, runs, messages, inbox, memories, notifications,
//!   tool executions, audit, usage). Walking an index in order (`SCAN x USING
//!   INDEX ..`) is allowed: those queries stop at their `LIMIT`;
//! - where a case names an index, that index serves it;
//! - where a case is `sorted`, the planner needs no temporary B-tree for its
//!   `ORDER BY` / `GROUP BY`.
//!
//! The app never runs `ANALYZE`, so the planner has no row statistics and
//! picks the same plan whatever the volume; the seed below is there so every
//! query also runs against real rows and the schema it names.

use aai_storage::Db;
use aai_storage::sqlx::{self, Row};

/// A value bound to the next placeholder.
#[derive(Clone, Copy)]
enum Arg {
    S(&'static str),
    I(i64),
}
use Arg::{I, S};

struct Case {
    name: &'static str,
    /// Where the SQL lives, for whoever updates this copy.
    source: &'static str,
    sql: String,
    args: Vec<Arg>,
    /// The index the plan must use, if any.
    index: Option<&'static str>,
    /// No temporary B-tree allowed.
    sorted: bool,
}

fn case(name: &'static str, source: &'static str, sql: impl Into<String>, args: &[Arg]) -> Case {
    Case {
        name,
        source,
        sql: sql.into(),
        args: args.to_vec(),
        index: None,
        sorted: false,
    }
}

impl Case {
    fn using(mut self, index: &'static str) -> Self {
        self.index = Some(index);
        self
    }
    fn sorted(mut self) -> Self {
        self.sorted = true;
        self
    }
}

// ---- SQL fragments copied from the crates that own them ----

/// aai-tasks/src/repo/task_repo.rs:181
const TASK_COLS: &str = "id, company_id, project_id, parent_id, department_id, assignee_id, title, description, priority, status, \
                    status_reason, spec, result, deadline, created_at, updated_at, completed_at, \
                    milestone_id, category, phase, custom_status_id, responsible_manager_id, progress_note, \
                    started_at, status_changed_at, active_micros, rank, pause";

/// aai-tasks/src/repo/task_repo.rs:175
const OPEN_BLOCKER_EXISTS: &str = "EXISTS (SELECT 1 FROM task_dependencies d \
     JOIN tasks dt ON dt.id = d.depends_on_id \
     WHERE d.task_id = tasks.id AND dt.status <> 'completed' \
       AND NOT EXISTS (SELECT 1 FROM task_dependency_overrides o \
                       WHERE o.task_id = d.task_id AND o.depends_on_id = d.depends_on_id))";

/// aai-tasks/src/repo/history_repo.rs:26
const HISTORY_COLS: &str = "seq, task_id, company_id, from_status, to_status, at, actor, reason, cause, failure_category, origin";

/// aai-runtime/src/store.rs:65
const RUN_COLS: &str = "id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at";

/// aai-comms/src/notification/service.rs:29
const NOTE_COLS: &str = "id, kind, severity, title, body, task_id, project_id, employee_id, company_id, account_id, created_at, read_at, dismissed_at";

/// aai-comms/src/service/messages.rs:19
const MESSAGE_SELECT: &str = "SELECT m.seq, m.id, m.channel_id, m.author, m.kind, m.body, m.payload, m.thread_root, m.refs, \
     m.attachments, m.created_at, m.edited_at, \
     (SELECT COUNT(*) FROM comms_messages r WHERE r.thread_root = m.id AND r.deleted_at IS NULL) AS reply_count \
     FROM comms_messages m";

/// aai-comms/src/service/inbox.rs:119
const INBOX_SELECT: &str = "SELECT i.id, i.recipient, i.reason, i.message_id, i.channel_id, i.created_at, i.handled_at, \
     m.author, m.kind, m.body \
     FROM comms_inbox i JOIN comms_messages m ON m.id = i.message_id";

/// aai-memory/src/store.rs:17
const MEMORY_COLS: &str = "m.id, m.scope_level, m.scope_id, m.kind, m.title, m.content, m.tags, m.importance, m.confidence, \
     m.source, m.extra_sources, m.created_by, m.created_at, m.updated_at, m.last_accessed_at, m.access_count, \
     m.expires_at, m.superseded_by, m.version";

/// aai-memory/src/store.rs:22
const BM25: &str = "bm25(memories_fts, 4.0, 1.0, 2.0)";

/// aai-tools/src/audit.rs:95
const TOOL_AUDIT_COLS: &str = "id, at, run_id, employee_id, task_id, company_id, tool, tool_version, args_digest, summary, risk, effect, decision, \
                    outcome, error_code, error, approval_id, files_modified, output_bytes, truncated, duration_ms";

const NOW: &str = "2026-06-01T00:00:00.000000Z";

fn cases() -> Vec<Case> {
    vec![
        // ---- tasks ----
        case(
            "worker pass: tasks by status, across companies",
            "aai-tasks/src/repo/task_repo.rs:465 (TaskFilter::default().with_status, aai-workforce/src/worker.rs:154)",
            format!("SELECT {TASK_COLS} FROM tasks WHERE status IN (?) ORDER BY created_at, id"),
            &[S("assigned")],
        )
        .using("idx_tasks_status_created")
        .sorted(),
        case(
            "task list of a company",
            "aai-tasks/src/repo/task_repo.rs:465 (TaskFilter::company)",
            format!("SELECT {TASK_COLS} FROM tasks WHERE company_id = ? ORDER BY created_at, id"),
            &[S("c3")],
        ),
        case(
            "task board: company and statuses",
            "aai-tasks/src/repo/task_repo.rs:465",
            format!("SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND status IN (?,?) ORDER BY created_at, id"),
            &[S("c3"), S("ready"), S("assigned")],
        )
        .using("idx_tasks_company_status"),
        case(
            "subtasks",
            "aai-tasks/src/repo/task_repo.rs:465 (TaskFilter::with_parent)",
            format!("SELECT {TASK_COLS} FROM tasks WHERE parent_id = ? ORDER BY created_at, id"),
            &[S("t5")],
        )
        .using("idx_tasks_parent"),
        case(
            "project tasks",
            "aai-tasks/src/repo/task_repo.rs:465 (TaskFilter::project)",
            format!("SELECT {TASK_COLS} FROM tasks WHERE project_id = ? ORDER BY created_at, id"),
            &[S("p3")],
        )
        .using("idx_tasks_project"),
        case(
            "assignee tasks",
            "aai-tasks/src/repo/task_repo.rs:465 (TaskFilter::with_assignee)",
            format!("SELECT {TASK_COLS} FROM tasks WHERE assignee_id = ? ORDER BY created_at, id"),
            &[S("e7")],
        )
        .using("idx_tasks_assignee"),
        case(
            "overdue tasks of a company",
            "aai-tasks/src/repo/task_repo.rs:436",
            format!(
                "SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND deadline IS NOT NULL AND deadline < ? \
                 AND status NOT IN ('completed','cancelled') ORDER BY created_at, id"
            ),
            &[S("c3"), S(NOW)],
        ),
        case(
            "blocked tasks of a company",
            "aai-tasks/src/repo/task_repo.rs:449",
            format!("SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND {OPEN_BLOCKER_EXISTS} ORDER BY created_at, id"),
            &[S("c3")],
        ),
        case(
            "claim a Ready task",
            "aai-tasks/src/repo/task_repo.rs:315",
            format!(
                "UPDATE tasks SET assignee_id = ?1, status = 'in_progress', status_reason = NULL, \
                 updated_at = ?2, status_changed_at = ?2, started_at = COALESCE(started_at, ?2), \
                 phase = NULL, custom_status_id = NULL \
                 WHERE id = ?3 AND status = 'ready' AND assignee_id IS NULL AND NOT {OPEN_BLOCKER_EXISTS}"
            ),
            &[S("e1"), S(NOW), S("t10")],
        )
        .using("sqlite_autoindex_tasks_1"),
        case(
            "neighbour rank",
            "aai-tasks/src/repo/task_repo.rs:618",
            "SELECT MAX(rank) FROM tasks WHERE company_id = ? AND rank < ? AND id <> ?",
            &[S("c3"), I(100_000), S("t3")],
        )
        .using("idx_tasks_company_rank")
        .sorted(),
        case(
            "renumber ranks (one UPDATE .. FROM)",
            "aai-tasks/src/repo/task_repo.rs:650",
            "UPDATE tasks SET rank = ordered.n * ?2 \
             FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY rank, created_at, id) AS n \
                   FROM tasks WHERE company_id = ?1) AS ordered \
             WHERE tasks.id = ordered.id",
            &[S("c3"), I(1024)],
        ),
        case(
            "task list page after a cursor",
            "aai-tasks/src/repo/task_repo.rs:458-465 (list_page_at)",
            format!(
                "SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND (created_at > ? OR (created_at = ? AND id > ?)) \
                 ORDER BY created_at, id LIMIT ?"
            ),
            &[S("c3"), S("2026-01-02"), S("2026-01-02"), S("t10"), I(100)],
        ),
        case(
            "scheduler: open work per assignee",
            "aai-tasks/src/repo/task_repo.rs:503 (active_workload)",
            "SELECT assignee_id, COUNT(*) AS n FROM tasks \
             WHERE company_id = ? AND status IN (?,?,?,?) AND assignee_id IS NOT NULL \
             GROUP BY assignee_id",
            &[S("c3"), S("assigned"), S("in_progress"), S("reviewing"), S("testing")],
        )
        .using("idx_tasks_company_status"),
        case(
            "scheduler: Ready unassigned tasks",
            "aai-tasks/src/scheduler.rs:237 -> task_repo.rs:465",
            format!(
                "SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND assignee_id IS NULL AND status IN (?) \
                 ORDER BY created_at, id"
            ),
            &[S("c3"), S("ready")],
        )
        .sorted(),
        case(
            "descendants of a task (subtask tree, task progress)",
            "aai-tasks/src/repo/task_repo.rs:535",
            format!(
                "WITH RECURSIVE below(id) AS ( \
                     SELECT id FROM tasks WHERE parent_id = ?1 AND +company_id = ?2 \
                     UNION SELECT t.id FROM tasks t JOIN below b ON t.parent_id = b.id WHERE +t.company_id = ?2) \
                 SELECT {TASK_COLS} FROM tasks WHERE id IN (SELECT id FROM below) ORDER BY created_at, id"
            ),
            &[S("t5"), S("c5")],
        )
        .using("idx_tasks_parent"),
        case(
            "tasks on milestones (milestone list)",
            "aai-tasks/src/repo/task_repo.rs:550",
            format!(
                "SELECT {TASK_COLS} FROM tasks WHERE company_id = ? AND milestone_id IS NOT NULL \
                 ORDER BY created_at, id"
            ),
            &[S("c3")],
        ),
        case(
            "report: timing of tasks completed in a range",
            "aai-tasks/src/repo/task_repo.rs:567",
            "SELECT id, started_at, active_micros FROM tasks WHERE company_id = ?1 AND id IN ( \
                 SELECT task_id FROM task_status_history \
                 WHERE company_id = ?1 AND at >= ?2 AND at < ?3 AND to_status = 'completed')",
            &[S("c3"), S("2026-01-02"), S("2026-01-03")],
        )
        .using("idx_task_history_company_at_status"),
        case(
            "task search index: trigger row lookup",
            "migration 0032 triggers task_search_update / task_search_delete",
            "SELECT key FROM task_search_keys WHERE task_id = ?",
            &[S("t10")],
        )
        .using("sqlite_autoindex_task_search_keys_1"),
        // ---- task history ----
        case(
            "history of a task",
            "aai-tasks/src/repo/history_repo.rs:62",
            format!("SELECT {HISTORY_COLS} FROM task_status_history WHERE task_id = ? ORDER BY seq"),
            &[S("t10")],
        )
        .using("idx_task_history_task")
        .sorted(),
        case(
            "history of a company in a time range",
            "aai-tasks/src/repo/history_repo.rs:99",
            format!(
                "SELECT {HISTORY_COLS} FROM task_status_history
             WHERE company_id = ? AND at >= ? AND at < ? ORDER BY seq"
            ),
            &[S("c3"), S("2026-01-02"), S("2026-01-03")],
        )
        .using("idx_task_history_company_at_status"),
        case(
            "recent history of a project",
            "aai-tasks/src/repo/history_repo.rs:117",
            "SELECT h.seq, h.task_id, h.company_id, h.from_status, h.to_status, h.at, h.actor,
                    h.reason, h.cause, h.failure_category
             FROM task_status_history h JOIN tasks t ON t.id = h.task_id
             WHERE t.project_id = ? ORDER BY h.seq DESC LIMIT ?",
            &[S("p3"), I(50)],
        ),
        case(
            "events about a task",
            "aai-tasks/src/repo/history_repo.rs:139",
            "SELECT kind, at, summary, payload FROM events
             WHERE (CASE WHEN json_valid(payload) THEN json_extract(payload, '$.task_id') END) = ?
             ORDER BY at DESC, id DESC LIMIT ?",
            &[S("t10"), I(50)],
        )
        .using("idx_events_payload_task"),
        case(
            "dependencies of a company",
            "aai-tasks/src/repo/dependency_repo.rs:65",
            "SELECT d.task_id, d.depends_on_id FROM task_dependencies d
             JOIN tasks t ON t.id = d.task_id
             WHERE t.company_id = ? ORDER BY d.task_id, d.depends_on_id",
            &[S("c3")],
        ),
        // ---- agent runs ----
        case(
            "open runs by status",
            "aai-runtime/src/store.rs:141",
            format!("SELECT {RUN_COLS} FROM agent_runs WHERE status IN (?,?,?) ORDER BY created_at"),
            &[S("working"), S("paused"), S("idle")],
        )
        .using("idx_runs_status"),
        case(
            "runs of an employee",
            "aai-runtime/src/store.rs:157",
            format!("SELECT {RUN_COLS} FROM agent_runs WHERE employee_id=? ORDER BY created_at DESC LIMIT ?"),
            &[S("e7"), I(20)],
        )
        .using("idx_runs_employee")
        .sorted(),
        case(
            "runs of a task (open_run, once per task per worker pass)",
            "aai-runtime/src/store.rs:168",
            format!("SELECT {RUN_COLS} FROM agent_runs WHERE task_id=? ORDER BY created_at"),
            &[S("t10")],
        )
        .using("idx_runs_task"),
        case(
            "most recently updated runs",
            "aai-runtime/src/store.rs:179",
            format!("SELECT {RUN_COLS} FROM agent_runs ORDER BY updated_at DESC LIMIT ?"),
            &[I(500)],
        )
        .using("idx_runs_updated")
        .sorted(),
        // ---- events / activity ----
        case(
            "recent events",
            "aai-storage/src/events.rs:36",
            "SELECT id, kind, at, summary, payload FROM events ORDER BY at DESC, id DESC LIMIT ?",
            &[I(100)],
        )
        .using("idx_events_at"),
        case(
            "activity page after a cursor",
            "aai-app/src/activity.rs:84-125",
            "SELECT id, kind, at, summary, payload FROM events WHERE 1 = 1 AND (at < ? OR (at = ? AND id < ?)) \
             ORDER BY at DESC, id DESC LIMIT 51",
            &[S("2026-01-10"), S("2026-01-10"), S("zz")],
        )
        .using("idx_events_at"),
        case(
            "activity page of some kinds",
            "aai-app/src/activity.rs:84-125",
            "SELECT id, kind, at, summary, payload FROM events WHERE 1 = 1 AND kind IN (?, ?) \
             ORDER BY at DESC, id DESC LIMIT 51",
            &[S("task_created"), S("run_started")],
        ),
        case(
            "analytics: events of some kinds in a window",
            "aai-analytics/src/events.rs:55",
            "SELECT ev.kind, ev.at, ev.summary, ev.payload FROM events ev WHERE ev.kind IN ( ?, ?) \
             AND ev.at >= ? AND ev.at < ? ORDER BY ev.at, ev.id",
            &[S("task_created"), S("run_finished"), S("2026-01-02"), S("2026-01-03")],
        )
        .using("idx_analytics_events_kind_at"),
        // ---- notifications ----
        case(
            "unread notification count",
            "aai-comms/src/notification/service.rs:378",
            "SELECT COUNT(*) FROM notifications WHERE read_at IS NULL AND dismissed_at IS NULL",
            &[],
        )
        .using("idx_notifications_unread"),
        case(
            "notification centre",
            "aai-comms/src/notification/service.rs:305-349",
            format!(
                "SELECT {NOTE_COLS} FROM notifications WHERE 1 = 1 AND dismissed_at IS NULL \
                 ORDER BY (read_at IS NOT NULL), created_at DESC, id DESC LIMIT ? OFFSET ?"
            ),
            &[I(50), I(0)],
        )
        .using("idx_notifications_listing")
        .sorted(),
        case(
            "notification centre, page after a read cursor",
            "aai-comms/src/notification/service.rs:23 (KEYSET_IN_READ), :305-349",
            format!(
                "SELECT {NOTE_COLS} FROM notifications WHERE 1 = 1 AND dismissed_at IS NULL \
                 AND (read_at IS NOT NULL) = 1 AND created_at <= ? AND (created_at < ? OR id < ?) \
                 ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
            ),
            &[S("2026-01-02"), S("2026-01-02"), S("n10"), I(50), I(0)],
        )
        .using("idx_notifications_listing")
        .sorted(),
        case(
            "notification centre, page after an unread cursor",
            "aai-comms/src/notification/service.rs:26 (KEYSET_IN_UNREAD), :305-349",
            format!(
                "SELECT {NOTE_COLS} FROM notifications WHERE 1 = 1 AND dismissed_at IS NULL \
                 AND (((read_at IS NOT NULL) = 0 AND created_at <= ? AND (created_at < ? OR id < ?)) OR (read_at IS NOT NULL) = 1) \
                 ORDER BY (read_at IS NOT NULL), created_at DESC, id DESC LIMIT ? OFFSET ?"
            ),
            &[S("2026-01-02"), S("2026-01-02"), S("n10"), I(50), I(0)],
        )
        .using("idx_notifications_listing")
        .sorted(),
        case(
            "notification centre, unread of a company",
            "aai-comms/src/notification/service.rs:305-349",
            format!(
                "SELECT {NOTE_COLS} FROM notifications WHERE 1 = 1 AND read_at IS NULL AND dismissed_at IS NULL \
                 AND company_id = ? ORDER BY (read_at IS NOT NULL), created_at DESC, id DESC LIMIT ? OFFSET ?"
            ),
            &[S("c3"), I(50), I(0)],
        ),
        case(
            "notifications of a deleted task",
            "migrations 0024 trigger tasks_cleanup_comms_memory; NotificationFilter.task",
            "DELETE FROM notifications WHERE task_id = ?",
            &[S("t10")],
        )
        .using("idx_notifications_task"),
        case(
            "notification dedupe",
            "aai-comms/src/notification/service.rs:175",
            "SELECT id FROM notifications WHERE dedupe_key = ? AND created_at > ? ORDER BY created_at DESC LIMIT 1",
            &[S("d3"), S("2026-01-01")],
        )
        .using("idx_notifications_dedupe"),
        // ---- comms ----
        case(
            "channel messages page",
            "aai-comms/src/service/messages.rs:441-452",
            format!("{MESSAGE_SELECT} WHERE m.channel_id = ? AND m.deleted_at IS NULL AND m.seq < ? ORDER BY m.seq DESC LIMIT ?"),
            &[S("ch3"), I(5_000), I(51)],
        )
        .using("idx_comms_messages_channel")
        .sorted(),
        case(
            "top-level channel messages page",
            "aai-comms/src/service/messages.rs:386",
            format!("{MESSAGE_SELECT} WHERE m.channel_id = ? AND m.thread_root IS NULL AND m.deleted_at IS NULL ORDER BY m.seq DESC LIMIT ?"),
            &[S("ch3"), I(51)],
        )
        .using("idx_comms_messages_channel")
        .sorted(),
        case(
            "thread page",
            "aai-comms/src/service/messages.rs:413",
            format!("{MESSAGE_SELECT} WHERE m.thread_root = ? AND m.deleted_at IS NULL ORDER BY m.seq ASC LIMIT ?"),
            &[S("m0"), I(51)],
        )
        .using("idx_comms_messages_thread")
        .sorted(),
        case(
            "inbox",
            "aai-comms/src/service/inbox.rs:329-336",
            format!("{INBOX_SELECT} WHERE i.recipient = ? AND m.deleted_at IS NULL AND i.handled_at IS NULL ORDER BY i.id DESC LIMIT ?"),
            &[S("employee:e3"), I(50)],
        )
        .using("idx_comms_inbox_recipient")
        .sorted(),
        case(
            "unread inbox count",
            "aai-comms/src/service/inbox.rs:353",
            "SELECT COUNT(*) FROM comms_inbox WHERE recipient = ? AND handled_at IS NULL",
            &[S("employee:e3")],
        )
        .using("idx_comms_inbox_recipient"),
        case(
            "inbox entries of a deleted message",
            "aai-comms/src/service/messages.rs:343; FK comms_inbox.message_id ON DELETE CASCADE",
            "DELETE FROM comms_inbox WHERE message_id = ?",
            &[S("m10")],
        )
        .using("idx_comms_inbox_message"),
        case(
            "inbox entries of a deleted channel",
            "FK comms_inbox.channel_id ON DELETE CASCADE (migration 0009)",
            "DELETE FROM comms_inbox WHERE channel_id = ?",
            &[S("ch3")],
        )
        .using("idx_comms_inbox_channel"),
        case(
            "unread counts per channel",
            "aai-comms/src/service/read_state.rs:133",
            "SELECT mb.channel_id AS channel_id, COUNT(m.seq) AS unread, rs.last_read_message_id AS last_read
             FROM comms_members mb
             JOIN comms_channels c ON c.id = mb.channel_id AND c.archived_at IS NULL
             LEFT JOIN comms_read_state rs ON rs.channel_id = mb.channel_id AND rs.participant = mb.participant
             LEFT JOIN comms_messages m ON m.channel_id = mb.channel_id AND m.deleted_at IS NULL
                  AND m.author <> mb.participant AND m.seq > COALESCE(rs.last_read_seq, 0)
             WHERE mb.participant = ?
             GROUP BY mb.channel_id, rs.last_read_message_id
             ORDER BY c.created_at, c.id",
            &[S("employee:e3")],
        ),
        case(
            "posting rate limit",
            "aai-comms/src/service/messages.rs:196",
            "SELECT COUNT(*) FROM comms_messages WHERE channel_id = ? AND author = ? AND created_at > ?",
            &[S("ch3"), S("employee:e3"), S("2026-01-01")],
        )
        .using("idx_comms_messages_author"),
        // ---- memory ----
        case(
            "memories of a scope, newest first",
            "aai-memory/src/store.rs:294",
            format!(
                "SELECT {MEMORY_COLS}, m.seq FROM memories m WHERE ((m.scope_level = ? AND m.scope_id = ?)) AND m.superseded_by IS NULL \
                 AND (m.expires_at IS NULL OR m.expires_at > ?) ORDER BY m.seq DESC LIMIT ? OFFSET ?"
            ),
            &[S("employee"), S("e3"), S(NOW), I(50), I(0)],
        ),
        case(
            "memories of a scope, page after a cursor",
            "aai-memory/src/store.rs:294",
            format!(
                "SELECT {MEMORY_COLS}, m.seq FROM memories m WHERE ((m.scope_level = ? AND m.scope_id = ?)) AND m.superseded_by IS NULL \
                 AND (m.expires_at IS NULL OR m.expires_at > ?) AND m.seq < ? ORDER BY m.seq DESC LIMIT ? OFFSET ?"
            ),
            &[S("employee"), S("e3"), S(NOW), I(2_000), I(50), I(0)],
        ),
        case(
            "memory decay batch",
            "aai-memory/src/store.rs:538",
            "SELECT seq, id, importance, created_at, decayed_at FROM memories \
             WHERE access_count = 0 AND superseded_by IS NULL AND kind <> 'instruction' AND created_at < ? \
             AND seq > ? ORDER BY seq LIMIT ?",
            &[S(NOW), I(0), I(500)],
        )
        .sorted(),
        case(
            "most important memories of two scopes",
            "aai-memory/src/store.rs:329",
            format!(
                "SELECT {MEMORY_COLS} FROM memories m WHERE ((m.scope_level = ? AND m.scope_id = ?) OR (m.scope_level = ? AND m.scope_id = ?)) \
                 AND m.superseded_by IS NULL AND (m.expires_at IS NULL OR m.expires_at > ?) \
                 ORDER BY m.importance DESC, m.seq DESC LIMIT ?"
            ),
            &[S("employee"), S("e3"), S("company"), S("c3"), S(NOW), I(20)],
        ),
        case(
            "memory full-text search",
            "aai-memory/src/store.rs:349",
            format!(
                "SELECT {MEMORY_COLS}, {BM25} AS bm25_rank FROM memories_fts JOIN memories m ON m.seq = memories_fts.rowid \
                 WHERE memories_fts MATCH ? AND ((m.scope_level = ? AND m.scope_id = ?)) AND m.superseded_by IS NULL \
                 ORDER BY bm25_rank, m.seq LIMIT ?"
            ),
            &[S("words"), S("employee"), S("e3"), I(20)],
        ),
        case(
            "memory vectors of a scope",
            "aai-memory/src/store.rs:372",
            "SELECT m.id, v.vector FROM memory_vectors v JOIN memories m ON m.id = v.memory_id \
             WHERE v.embedder_id = ? AND v.dimensions = ? AND ((m.scope_level = ? AND m.scope_id = ?))",
            &[S("emb"), I(3), S("employee"), S("e3")],
        ),
        case(
            "memory exact dedupe",
            "aai-memory/src/store.rs:255",
            format!(
                "SELECT {MEMORY_COLS} FROM memories m WHERE m.scope_level = ? AND m.scope_id = ? AND m.kind = ? \
                 AND m.content_hash = ? AND m.superseded_by IS NULL ORDER BY m.seq LIMIT 1"
            ),
            &[S("employee"), S("e3"), S("fact"), S("h3")],
        ),
        // ---- tool audit ----
        case(
            "tool audit, newest first",
            "aai-tools/src/audit.rs:191",
            format!("SELECT {TOOL_AUDIT_COLS} FROM tool_audit ORDER BY at DESC, id DESC LIMIT ?"),
            &[I(100)],
        ),
        case(
            "tool audit of an employee",
            "aai-tools/src/audit.rs:179",
            format!("SELECT {TOOL_AUDIT_COLS} FROM tool_audit WHERE employee_id=? ORDER BY at DESC, id DESC LIMIT ?"),
            &[S("e3"), I(100)],
        )
        .using("idx_tool_audit_employee"),
        case(
            "tool audit of a run",
            "aai-tools/src/audit.rs:164",
            format!("SELECT {TOOL_AUDIT_COLS} FROM tool_audit WHERE run_id=? ORDER BY at, id"),
            &[S("r3")],
        )
        .using("idx_tool_audit_run"),
        // ---- analytics ----
        case(
            "overview: failed transitions of a company",
            "aai-analytics/src/overview.rs:147",
            "SELECT COALESCE(SUM(to_status = 'failed'), 0) AS n, COUNT(*) AS rows_seen
         FROM task_status_history WHERE company_id = ?",
            &[S("c3")],
        )
        .using("COVERING INDEX idx_task_history_company_at_status"),
        case(
            "overview: open runs of a company",
            "aai-analytics/src/overview.rs:158",
            "SELECT status AS k, COUNT(*) AS n FROM agent_runs WHERE company_id = ? AND finished_at IS NULL GROUP BY status",
            &[S("c3")],
        )
        .using("idx_analytics_runs_company"),
        case(
            "overview: tasks of a company",
            "aai-analytics/src/overview.rs:113",
            "SELECT id, parent_id, status, deadline,
                CAST(CASE WHEN json_valid(spec) THEN json_extract(spec, '$.estimated_effort') END AS REAL) AS effort
         FROM tasks WHERE company_id = ?",
            &[S("c3")],
        ),
        case(
            "activity: uncertain tool executions",
            "aai-analytics/src/activity.rs:233-239",
            "SELECT x.started_at, x.tool, x.effect, x.run_id, r.employee_id, r.company_id, r.task_id
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id
         WHERE x.status = 'uncertain' AND x.started_at >= ? AND x.started_at < ?",
            &[S("2026-01-01"), S("2026-02-01")],
        )
        .using("idx_tool_exec_uncertain"),
        case(
            "activity: failed tasks",
            "aai-analytics/src/activity.rs:261",
            "SELECT h.at, h.task_id, h.company_id, h.reason, h.failure_category, t.title, t.assignee_id
         FROM task_status_history h LEFT JOIN tasks t ON t.id = h.task_id
         WHERE h.to_status = 'failed' AND h.at >= ? AND h.at < ?",
            &[S("2026-01-01"), S("2026-02-01")],
        )
        .using("idx_analytics_task_history_to"),
        case(
            "workforce: tasks of a company with their history counts",
            "aai-analytics/src/workforce/mod.rs:223-245",
            "SELECT t.id, t.assignee_id, COALESCE(e.department_id, t.department_id) AS department_id,
                t.status, t.created_at, t.started_at, t.completed_at, t.deadline,
                CASE WHEN t.status NOT IN ('completed', 'cancelled') THEN
                    CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.estimated_effort') END AS REAL)
                END AS effort,
                (SELECT COUNT(*) FROM task_status_history h WHERE h.task_id = t.id AND h.at < ?) AS history_rows
         FROM tasks t LEFT JOIN employees e ON e.id = t.assignee_id WHERE 1 = 1 AND t.company_id = ?",
            &[S(NOW), S("c3")],
        )
        .using("idx_task_history_task"),
        case(
            "workforce: history of the tasks that need it",
            "aai-analytics/src/workforce/mod.rs:285-320",
            "SELECT h.task_id, h.from_status, h.to_status, h.at FROM task_status_history h WHERE h.at < ? \
             AND h.task_id IN (SELECT value FROM json_each(?) \
             UNION SELECT hr.task_id FROM task_status_history hr WHERE hr.at >= ? AND hr.at < ? AND hr.company_id = ? \
             UNION SELECT hb.task_id FROM task_status_history hb WHERE hb.to_status = 'blocked' AND hb.at < ? AND hb.company_id = ? \
             AND NOT EXISTS (SELECT 1 FROM task_status_history hn
                         WHERE hn.task_id = hb.task_id AND hn.seq > hb.seq AND hn.at < ?)) ORDER BY h.seq",
            &[
                S(NOW),
                S(r#"["t5","t15"]"#),
                S("2026-01-02"),
                S("2026-01-03"),
                S("c3"),
                S("2026-01-03"),
                S("c3"),
                S("2026-01-03"),
            ],
        )
        .using("idx_task_history_task"),
        case(
            "workforce: tool executions in a range",
            "aai-analytics/src/workforce/mod.rs:709-718",
            "SELECT r.employee_id, x.status, COUNT(*) AS n
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id WHERE x.started_at >= ? AND x.started_at < ? \
             GROUP BY r.employee_id, x.status",
            &[S("2026-01-01"), S("2026-02-01")],
        )
        .using("idx_analytics_tool_exec_started"),
        case(
            "workforce: cost of tasks completed in a range",
            "aai-analytics/src/workforce/mod.rs:555",
            "SELECT u.task_id, TOTAL(u.cost_usd) AS cost, SUM(u.cost_usd IS NOT NULL) AS known,
                SUM(u.success = 1 AND u.cost_usd IS NULL) AS missing
         FROM model_usage u JOIN tasks t ON t.id = u.task_id WHERE t.completed_at >= ? AND t.completed_at < ? \
             AND t.company_id = ? GROUP BY u.task_id",
            &[S("2026-01-01"), S("2026-02-01"), S("c3")],
        )
        .using("idx_analytics_usage_task"),
        case(
            "project analytics: history",
            "aai-analytics/src/projects/mod.rs:409",
            "SELECT h.task_id, h.to_status, h.at FROM task_status_history h
         JOIN tasks t ON t.id = h.task_id WHERE t.project_id = ? ORDER BY h.seq",
            &[S("p3")],
        ),
        case(
            "usage by time bucket",
            "aai-app/src/analytics.rs:41",
            "SELECT strftime(?1, at, ?2) AS bucket, COUNT(*) AS requests, COALESCE(SUM(success = 0), 0) AS failures,
                    COALESCE(SUM(input_tokens), 0) AS input_tokens, COALESCE(SUM(output_tokens), 0) AS output_tokens,
                    COALESCE(SUM(cost_usd), 0.0) AS cost, COALESCE(SUM(success = 1 AND cost_usd IS NULL), 0) AS unknown_cost
             FROM model_usage WHERE at >= ?3 GROUP BY bucket ORDER BY bucket",
            &[S("%Y-%m-%d"), S("+0 hours"), S("2026-01-01")],
        )
        .using("idx_usage_at"),
        case(
            "conversation list with message counts",
            "aai-app/src/conversations.rs:171 + :221",
            "SELECT c.id, c.title, c.system_prompt, c.account_id, c.model_id, c.created_at, c.updated_at,
    (SELECT COUNT(*) FROM conversation_messages m WHERE m.conversation_id = c.id) AS message_count
    FROM conversations c ORDER BY c.updated_at DESC, c.id DESC",
            &[],
        )
        .using("idx_conversations_updated"),
    ]
}

/// Tables that grow with the workforce; a plain scan of one is a regression.
/// Small, bounded tables (companies, channels, members) may be scanned.
const LARGE: &[&str] = &[
    "tasks",
    "task_status_history",
    "task_dependencies",
    "events",
    "agent_runs",
    "run_messages",
    "tool_executions",
    "tool_audit",
    "comms_messages",
    "comms_inbox",
    "memories",
    "memory_vectors",
    "notifications",
    "model_usage",
    "security_audit",
    "conversation_messages",
];

/// Common table aliases used by the queries above.
fn table_of(alias: &str) -> &str {
    match alias {
        "t" | "dt" => "tasks",
        "h" | "hr" | "hb" | "hn" => "task_status_history",
        "d" => "task_dependencies",
        "ev" => "events",
        "r" => "agent_runs",
        "x" => "tool_executions",
        "a" => "tool_audit",
        "m" => "comms_messages or memories",
        "i" => "comms_inbox",
        "u" => "model_usage",
        "v" => "memory_vectors",
        other => other,
    }
}

fn bind<'q>(
    mut q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    args: &[Arg],
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    for a in args {
        q = match *a {
            S(s) => q.bind(s),
            I(i) => q.bind(i),
        };
    }
    q
}

async fn plan(db: &Db, sql: &str, args: &[Arg]) -> Vec<String> {
    let q = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")));
    bind(q, args)
        .fetch_all(db.pool())
        .await
        .unwrap_or_else(|e| panic!("EXPLAIN failed for {sql}: {e}"))
        .iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect()
}

/// Every problem with a plan, empty when it is fine.
fn problems(c: &Case, plan: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in plan {
        if let Some(rest) = line.strip_prefix("SCAN ") {
            let alias = rest.split_whitespace().next().unwrap_or("");
            let walks_index = rest.contains(" USING ");
            let table = table_of(alias);
            let large = LARGE.iter().any(|t| table.split(" or ").any(|x| x == *t));
            if large && !walks_index && !rest.contains("VIRTUAL TABLE") {
                out.push(format!("full scan of {table}: {line}"));
            }
        }
        if c.sorted && line.contains("TEMP B-TREE") {
            out.push(format!("sorts in a temporary B-tree: {line}"));
        }
    }
    if let Some(index) = c.index
        && !plan.iter().any(|l| l.contains(index))
    {
        out.push(format!("does not use {index}"));
    }
    out
}

/// A busy-looking workforce, generated in SQL. Every id follows a pattern
/// (`c3`, `e7`, `t10`, `ch3`, `m10`, ...) so the cases can bind real values.
const SEED: &[&str] = &[
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9)
     INSERT INTO companies (id, name, created_at, updated_at)
     SELECT 'c' || i, 'Company ' || i, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 299)
     INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
     SELECT 'e' || i, 'c' || (i % 10), 'Employee ' || i, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 49)
     INSERT INTO projects (id, company_id, name, status, created_at, updated_at)
     SELECT 'p' || i, 'c' || (i % 10), 'Project ' || i, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO tasks (id, company_id, project_id, parent_id, assignee_id, title, description, priority, status,
                        created_at, updated_at, completed_at, deadline, rank)
     SELECT 't' || i, 'c' || (i % 10), 'p' || (i % 50),
            CASE WHEN i >= 10 AND i % 5 = 0 THEN 't' || (i - 10) END,
            CASE WHEN i % 10 IN (0, 1) THEN NULL ELSE 'e' || (i % 300) END,
            'Task ' || i, 'Description ' || i, 'medium',
            CASE i % 10 WHEN 0 THEN 'ready' WHEN 1 THEN 'draft' WHEN 2 THEN 'assigned' WHEN 3 THEN 'in_progress'
                        WHEN 4 THEN 'waiting' ELSE 'completed' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            CASE WHEN i % 10 >= 5 THEN strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-02', '+' || i || ' minutes') END,
            CASE WHEN i % 3 = 0 THEN strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-08', '+' || i || ' minutes') END,
            i * 1024
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 10 UNION ALL SELECT i + 1 FROM n WHERE i < 2999)
     INSERT INTO task_dependencies (task_id, depends_on_id) SELECT 't' || i, 't' || (i - 10) FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19999)
     INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause)
     SELECT 't' || (i % 5000), 'c' || ((i % 5000) % 10), 'ready',
            CASE i % 4 WHEN 0 THEN 'failed' WHEN 1 THEN 'completed' ELSE 'in_progress' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), 'system', 'seed'
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19999)
     INSERT INTO events (id, kind, at, summary, payload)
     SELECT 'ev' || i,
            CASE i % 4 WHEN 0 THEN 'task_created' WHEN 1 THEN 'run_started' WHEN 2 THEN 'run_finished' ELSE 'task_status_changed' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), 'seed',
            CASE WHEN i % 2 = 0 THEN json_object('task_id', 't' || (i % 5000)) ELSE 'null' END
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at)
     SELECT 'r' || i, 'e' || (i % 300), 'c' || (i % 10), 't' || i,
            CASE WHEN i % 20 = 0 THEN 'working' ELSE 'completed' END, 'objective', '{}',
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || (i + 5) || ' minutes'),
            CASE WHEN i % 20 = 0 THEN NULL ELSE strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || (i + 5) || ' minutes') END
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at)
     SELECT 'r' || i, 'call' || i, 'fs.read', '{}', 'read',
            CASE WHEN i % 100 = 0 THEN 'uncertain' ELSE 'succeeded' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes')
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO tool_audit (id, at, run_id, employee_id, company_id, tool, args_digest, summary, decision, outcome)
     SELECT 'ta' || i, strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), 'r' || i,
            'e' || (i % 300), 'c' || (i % 10), 'fs.read', 'digest', 'read a file', 'allowed', 'success'
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, latency_ms, success, cost_usd)
     SELECT 'u' || i, strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), 'acc', 'model',
            'e' || (i % 300), 't' || i, 100, 1, 0.01
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 99)
     INSERT INTO comms_channels (id, company_id, kind, name, created_by, created_at)
     SELECT 'ch' || i, 'c' || (i % 10), 'team', 'Channel ' || i, 'owner', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 299)
     INSERT INTO comms_members (channel_id, participant, joined_at)
     SELECT 'ch' || (i % 100), 'employee:e' || i, '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
     INSERT INTO comms_messages (id, channel_id, author, kind, body, thread_root, created_at)
     SELECT 'm' || i, 'ch' || (i % 100), 'employee:e' || (i % 300), 'text', 'hello world ' || i,
            CASE WHEN i >= 100 AND i % 7 = 0 THEN 'm' || (i % 100) END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes')
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 2499)
     INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at, handled_at)
     SELECT 'employee:e' || (i % 300), 'mention', 'm' || (i * 4), 'ch' || ((i * 4) % 100), '2026-01-01T00:00:00Z',
            CASE WHEN i % 5 = 0 THEN NULL ELSE '2026-01-02T00:00:00Z' END
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1999)
     INSERT INTO notifications (id, kind, severity, title, task_id, company_id, dedupe_key, created_at, read_at, dismissed_at)
     SELECT 'n' || i, 'task_failed', 2, 'Task failed', 't' || i, 'c' || (i % 10), 'd' || i,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            CASE WHEN i % 4 = 0 THEN NULL ELSE '2026-02-01T00:00:00Z' END,
            CASE WHEN i % 3 = 0 THEN '2026-02-01T00:00:00Z' END
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO memories (id, scope_level, scope_id, kind, title, content, importance, confidence, source,
                           content_hash, created_at, updated_at)
     SELECT 'mem' || i, CASE WHEN i % 2 = 0 THEN 'employee' ELSE 'company' END,
            CASE WHEN i % 2 = 0 THEN 'e' || (i % 300) ELSE 'c' || (i % 10) END,
            'fact', 'Title ' || i, 'some words ' || i, 0.5, 0.5, '{}', 'h' || i,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes')
     FROM n",
];

async fn busy_db() -> Db {
    let db = Db::open_in_memory().await.unwrap();
    for statement in SEED {
        sqlx::query(*statement)
            .execute(db.pool())
            .await
            .unwrap_or_else(|e| panic!("seed failed: {e}\n{statement}"));
    }
    db
}

#[tokio::test]
async fn hot_queries_use_indexes() {
    let db = busy_db().await;
    let mut failures = Vec::new();
    for c in cases() {
        let plan = plan(&db, &c.sql, &c.args).await;
        // The query itself must run against the current schema too. Writes
        // run inside a transaction that is rolled back.
        let mut tx = db.pool().begin().await.unwrap();
        bind(sqlx::query(sqlx::AssertSqlSafe(c.sql.clone())), &c.args)
            .fetch_all(&mut *tx)
            .await
            .unwrap_or_else(|e| panic!("{} ({}) failed: {e}", c.name, c.source));
        tx.rollback().await.unwrap();
        let found = problems(&c, &plan);
        if !found.is_empty() {
            failures.push(format!(
                "{} [{}]\n  {}\n  plan: {plan:#?}",
                c.name,
                c.source,
                found.join("\n  ")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "hot queries lost their indexes:\n{}",
        failures.join("\n")
    );
}

#[tokio::test]
async fn the_detector_catches_a_full_scan() {
    // Guards the guard: a query on an unindexed column must be reported.
    let db = busy_db().await;
    let c = case(
        "unindexed",
        "this test",
        "SELECT id FROM tasks WHERE title = ?",
        &[S("Task 1")],
    );
    let plan = plan(&db, &c.sql, &c.args).await;
    assert!(!problems(&c, &plan).is_empty(), "{plan:?}");
    let sorted = case(
        "sorted",
        "this test",
        "SELECT id FROM tasks WHERE company_id = ? ORDER BY title",
        &[S("c1")],
    )
    .sorted();
    let plan = self::plan(&db, &sorted.sql, &sorted.args).await;
    assert!(!problems(&sorted, &plan).is_empty(), "{plan:?}");
}

#[tokio::test]
async fn the_index_migration_drops_only_redundant_indexes() {
    let db = Db::open_in_memory().await.unwrap();
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'index'")
            .fetch_all(db.pool())
            .await
            .unwrap();
    for gone in ["idx_events_kind", "idx_task_history_company_at"] {
        assert!(!names.iter().any(|n| n == gone), "{gone} should be dropped");
    }
    // What replaces them.
    for kept in [
        "idx_analytics_events_kind_at",
        "idx_task_history_company_at_status",
    ] {
        assert!(names.iter().any(|n| n == kept), "{kept} is missing");
    }
}
