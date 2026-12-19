//! Every statement the checks run. All are read-only `SELECT`s over tables
//! other crates own (see the crate README for why that is acceptable here);
//! values are always bound, never formatted in.

// ---------------------------------------------------------------- security

pub const AUTH_MODE: &str = "SELECT auth_mode FROM security_state WHERE id = 1";

/// ?1 action. Rows already exported into sealed segments are not counted.
pub const AUDIT_ACTION_COUNT: &str =
    "SELECT COUNT(*), MIN(at), MAX(at) FROM security_audit WHERE action = ?1";

pub const LATEST_SECURITY_POLICY: &str =
    "SELECT version, policy FROM security_policy_versions ORDER BY version DESC LIMIT 1";

// ----------------------------------------------------------------- backups

/// ?1 the completed status.
pub const LAST_COMPLETED_BACKUP: &str = "SELECT id, kind, finished_at FROM backup_history
     WHERE status = ?1 ORDER BY finished_at DESC LIMIT 1";

pub const LAST_BACKUP_ATTEMPT: &str = "SELECT id, kind, status, finished_at FROM backup_history
     ORDER BY finished_at DESC LIMIT 1";

// ------------------------------------------------------------ organisation

pub const COMPANIES: &str = "SELECT id, name, policy FROM companies ORDER BY name, id";

/// ?1 the retired status.
pub const EMPLOYED: &str = "SELECT e.id, e.name, c.name, e.profile
     FROM employees e JOIN companies c ON c.id = e.company_id
     WHERE e.status <> ?1 ORDER BY c.name, e.name, e.id";

// --------------------------------------------------------------------- MCP

/// Tools employees may call (server enabled, not untrusted, approved for
/// employees; tool enabled and still advertised) whose MCP policy does not
/// hold each call for a person although the tool can change things.
pub const MCP_UNGATED_TOOLS: &str = "SELECT s.id, s.name, t.name, t.side_effect, t.risk
     FROM mcp_servers s
     JOIN mcp_workforce_approvals w ON w.server_id = s.id
     JOIN mcp_tools t ON t.server_id = s.id
     WHERE s.enabled = 1 AND s.trust <> 'untrusted'
       AND t.enabled = 1 AND t.present = 1 AND t.requires_approval = 0
       AND t.risk <> 'critical'
       AND t.side_effect IN ('unknown', 'local_write', 'external_write', 'destructive')
     ORDER BY s.name, t.name";

pub const MCP_LAUNCH_NOT_APPROVED: &str = "SELECT s.id, s.name
     FROM mcp_servers s LEFT JOIN mcp_launch_approvals a ON a.server_id = s.id
     WHERE s.enabled = 1 AND json_extract(s.transport, '$.type') = 'stdio'
       AND a.server_id IS NULL
     ORDER BY s.name";

pub const MCP_CHANGED_TOOLS: &str = "SELECT s.id, s.name, t.name, t.changed_at
     FROM mcp_tools t JOIN mcp_servers s ON s.id = t.server_id
     WHERE s.enabled = 1 AND t.enabled = 1 AND t.present = 1
       AND t.approved_hash IS NOT NULL AND t.approved_hash <> t.definition_hash
     ORDER BY s.name, t.name";

pub const MCP_FAILING_SERVERS: &str = "SELECT id, name, last_error_at, last_connected_at
     FROM mcp_servers
     WHERE enabled = 1 AND last_error_at IS NOT NULL
       AND (last_connected_at IS NULL OR last_error_at > last_connected_at)
     ORDER BY name";

// ------------------------------------------------------------------ skills

/// ?1 the quarantined state.
pub const SKILL_QUARANTINED: &str = "SELECT p.id, p.name, v.version, v.state_reason,
            p.enabled, COALESCE(p.active_version = v.version, 0)
     FROM skill_package_versions v JOIN skill_packages p ON p.id = v.package_id
     WHERE v.state = ?1 ORDER BY p.name, v.version";

/// Versions agents are served from packages that did not ship with the app.
/// ?1 the approved state.
pub const SKILL_ACTIVE_THIRD_PARTY: &str =
    "SELECT p.id, p.name, v.version, v.signature, v.scan, v.granted
     FROM skill_packages p
     JOIN skill_package_versions v ON v.package_id = p.id AND v.version = p.active_version
     WHERE p.enabled = 1 AND p.first_party = 0 AND v.state = ?1
     ORDER BY p.name";

/// ?1 the pending-review state.
pub const SKILL_PENDING_COUNT: &str =
    "SELECT COUNT(*), MIN(updated_at) FROM skill_package_versions WHERE state = ?1";

// ------------------------------------------------------------------ bridge

pub const BRIDGE_ACTIVE_PEERS: &str =
    "SELECT device_id, name, grants, paired_at, last_seen_at FROM bridge_peers
     WHERE status = 'active' ORDER BY name, device_id";

// ------------------------------------------------------------------ health

/// ?1 the failed status, ?2 window start. Capped: a flood is still a flood.
pub const FAILED_RUNS: &str =
    "SELECT id, employee_id, COALESCE(json_extract(state, '$.status_reason'), '')
     FROM agent_runs WHERE status = ?1 AND updated_at >= ?2
     ORDER BY updated_at DESC LIMIT 5000";

/// Runs not finished. Which statuses count as "working" is decided in Rust
/// by `aai_runtime::AgentStatus::is_active`.
pub const UNFINISHED_RUNS: &str =
    "SELECT id, employee_id, status, objective, updated_at FROM agent_runs
     WHERE finished_at IS NULL ORDER BY updated_at";

/// ?1 window start, ?2 minimum count.
pub const MODEL_FAILURE_GROUPS: &str =
    "SELECT u.account_id, COALESCE(a.display_name, u.account_id), u.model_id,
            COALESCE(u.error_kind, 'unclassified'), COUNT(*), MAX(u.at)
     FROM model_usage u LEFT JOIN provider_accounts a ON a.id = u.account_id
     WHERE u.success = 0 AND u.at >= ?1
     GROUP BY u.account_id, u.model_id, COALESCE(u.error_kind, 'unclassified')
     HAVING COUNT(*) >= ?2
     ORDER BY COUNT(*) DESC, u.account_id, u.model_id";

/// ?1 window start, ?2 minimum count.
pub const TOOL_FAILURE_GROUPS: &str =
    "SELECT tool, outcome, COALESCE(error_code, ''), COUNT(*), COUNT(DISTINCT run_id), MAX(at)
     FROM tool_audit
     WHERE outcome IN ('error', 'timeout') AND at >= ?1
     GROUP BY tool, outcome, COALESCE(error_code, '')
     HAVING COUNT(*) >= ?2
     ORDER BY COUNT(*) DESC, tool";

/// ?1 created before.
pub const OLD_PENDING_APPROVALS: &str = "SELECT COUNT(*), MIN(created_at) FROM tool_approvals WHERE status = 'pending' AND created_at < ?1";

// ------------------------------------------------------------------- costs

/// Recorded cost per task in the window. ?1 window start.
pub const TASK_COSTS: &str = "SELECT u.task_id, t.title, SUM(u.cost_usd), COUNT(*)
     FROM model_usage u LEFT JOIN tasks t ON t.id = u.task_id
     WHERE u.task_id IS NOT NULL AND u.cost_usd IS NOT NULL AND u.at >= ?1
     GROUP BY u.task_id ORDER BY u.task_id";

/// Recorded cost per (employee, task) in the window. ?1 window start.
pub const EMPLOYEE_TASK_COSTS: &str =
    "SELECT u.employee_id, e.name, e.profile, u.task_id, t.title, SUM(u.cost_usd)
     FROM model_usage u
     JOIN employees e ON e.id = u.employee_id
     LEFT JOIN tasks t ON t.id = u.task_id
     WHERE u.task_id IS NOT NULL AND u.cost_usd IS NOT NULL AND u.at >= ?1
     GROUP BY u.employee_id, u.task_id ORDER BY e.name, u.task_id";

/// Month-to-date recorded spend of companies with a budget. A call belongs
/// to the company of its employee, else of its task (the attribution
/// `aai-analytics` uses). ?1 start of the month.
pub const COMPANY_MONTH_SPEND: &str = "SELECT c.id, c.name, c.monthly_budget_usd,
            COALESCE(SUM(u.cost_usd), 0),
            SUM(CASE WHEN u.cost_usd IS NULL THEN 1 ELSE 0 END)
     FROM model_usage u
     LEFT JOIN employees e ON e.id = u.employee_id
     LEFT JOIN tasks t ON t.id = u.task_id
     JOIN companies c ON c.id = COALESCE(e.company_id, t.company_id)
     WHERE c.monthly_budget_usd IS NOT NULL AND u.at >= ?1
     GROUP BY c.id ORDER BY c.name";
