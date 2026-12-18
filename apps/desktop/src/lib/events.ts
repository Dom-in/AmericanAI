/**
 * Maps backend events to the server-state they make stale.
 *
 * The backend pushes every domain event to the webview; the UI never polls.
 * Query keys are hierarchical (see `queryKeys`), so invalidating a prefix
 * refetches exactly the queries that can have changed and nothing else.
 */
import type { AppEvent, EventKind } from "./api";

export const queryKeys = {
  catalog: ["catalog"] as const,
  accounts: ["accounts"] as const,
  models: ["models"] as const,
  localProbes: ["local", "probes"] as const,
  conversations: ["conversations"] as const,
  conversationList: ["conversations", "list"] as const,
  conversationThread: (id: string) => ["conversations", "thread", id] as const,
  usage: ["usage"] as const,
  usageSummary: (since: string, accountId: string | null) => ["usage", "summary", since, accountId] as const,
  usageBreakdown: (since: string, by: string) => ["usage", "breakdown", since, by] as const,
  usageTimeseries: (since: string, bucket: string) => ["usage", "timeseries", since, bucket] as const,
  activity: ["activity"] as const,
  activityFeed: (kinds: readonly string[], pageSize: number) => ["activity", [...kinds].sort().join(","), pageSize] as const,
  // Security-relevant events are recorded in the audit trail as they happen: every event refreshes it.
  auditLog: (filters: unknown) => ["activity", "audit", JSON.stringify(filters)] as const,
  auditIntegrity: ["audit-integrity"] as const,
  settings: ["settings"] as const,
  emergencyStop: ["emergency-stop"] as const,
  system: ["system"] as const,

  companies: ["companies"] as const,
  companyList: ["companies", "list"] as const,
  companyOverview: (id: string) => ["companies", "overview", id] as const,
  companyTemplates: ["company-templates"] as const,
  companyTemplate: (id: string) => ["company-templates", id] as const,
  org: ["org"] as const,
  orgView: (companyId: string, includeRetired: boolean) => ["org", "view", companyId, includeRetired] as const,
  employeeProfile: (id: string) => ["org", "profile", id] as const,
  tasks: ["tasks"] as const,
  taskList: (filter: unknown) => ["tasks", "list", JSON.stringify(filter)] as const,
  taskBoard: (companyId: string) => ["tasks", "board", companyId] as const,
  taskDetail: (id: string) => ["tasks", "detail", id] as const,
  taskProposals: (companyId: string) => ["tasks", "proposals", companyId] as const,
  // Projects are made of tasks: they live under the tasks prefix, so every task change refreshes them.
  projectList: (companyId: string) => ["tasks", "projects", companyId] as const,
  projectDetail: (id: string) => ["tasks", "project", id] as const,
  // Planning sessions turn into projects and tasks; they refresh with them.
  planningSessions: (companyId: string) => ["tasks", "planning", companyId] as const,
  planningSession: (id: string) => ["tasks", "planning-session", id] as const,
  work: ["work"] as const,
  workCounts: ["work", "counts"] as const,
  briefing: ["work", "briefing"] as const,
  agentRuns: (companyId: string | null) => ["work", "runs", companyId] as const,
  run: (id: string) => ["work", "run", id] as const,
  approvals: ["approvals"] as const,
  approvalsPending: (companyId: string | null) => ["approvals", "pending", companyId] as const,
  approvalsDecided: (companyId: string | null) => ["approvals", "decided", companyId] as const,
  reviews: ["reviews"] as const,
  reviewsPending: (companyId: string | null) => ["reviews", "pending", companyId] as const,
  notifications: ["notifications"] as const,
  notificationList: ["notifications", "list"] as const,
  notificationCount: ["notifications", "count"] as const,
};

export type QueryKeyPrefix = readonly string[];

const K = queryKeys;

// A company's overview counts people and tasks, the briefing lists companies.
const ORG_CHANGE: QueryKeyPrefix[] = [K.org, K.companies, K.work];
// A task change can alter the board, a review queue, an employee's open work and the briefing.
const TASK_CHANGE: QueryKeyPrefix[] = [K.tasks, K.reviews, K.work, K.companies, K.org];
// A run changing state shows on the task, the employee and the agents screen.
const RUN_CHANGE: QueryKeyPrefix[] = [K.work, K.tasks, K.org, K.companies];

const BY_KIND: Partial<Record<EventKind, QueryKeyPrefix[]>> = {
  company_created: [K.companies, K.work],
  company_updated: [K.companies, K.work, K.org],
  company_deleted: [K.companies, K.work, K.org, K.tasks, K.approvals, K.reviews],
  department_created: ORG_CHANGE,
  department_deleted: ORG_CHANGE,
  employee_hired: ORG_CHANGE,
  employee_updated: ORG_CHANGE,
  employee_status_changed: ORG_CHANGE,
  employee_retired: [...ORG_CHANGE, K.tasks],
  manager_reassigned: ORG_CHANGE,
  project_created: [K.tasks],
  project_updated: [K.tasks],
  task_created: TASK_CHANGE,
  task_status_changed: TASK_CHANGE,
  task_assigned: TASK_CHANGE,
  // Also carries "work ended" and approval decisions (payload `change`).
  task_updated: [...TASK_CHANGE, K.approvals],
  task_commented: [K.tasks],
  milestone_created: [K.tasks],
  milestone_reached: [K.tasks],
  agent_started: RUN_CHANGE,
  agent_resumed: RUN_CHANGE,
  agent_status_changed: RUN_CHANGE,
  agent_completed: [...RUN_CHANGE, K.reviews, K.approvals],
  agent_failed: [...RUN_CHANGE, K.approvals],
  agent_paused: RUN_CHANGE,
  // The tool layer reports a new approval request as a blocked agent.
  agent_blocked: [...RUN_CHANGE, K.approvals],
  agent_requested_help: RUN_CHANGE,
  agent_handover: RUN_CHANGE,
  agent_model_switched: RUN_CHANGE,
  agent_recovered: RUN_CHANGE,
  account_connected: [K.accounts, K.localProbes],
  account_updated: [K.accounts, K.models, K.localProbes],
  // Removing an account cascades to its models.
  account_removed: [K.accounts, K.models, K.localProbes],
  account_health_changed: [K.accounts],
  // Discovery also records a successful contact on the account.
  models_discovered: [K.models, K.accounts],
  // A request writes a usage row, touches account health and marks the model verified.
  model_request_completed: [K.usage, K.accounts, K.models],
  model_fallback: [K.usage, K.accounts],
  settings_changed: [K.settings],
  // Stopping pauses runs in flight; releasing lets waiting ones continue.
  emergency_stop: [K.emergencyStop, K.work],
  emergency_resume: [K.emergencyStop, K.work],
};

/**
 * Query-key prefixes to invalidate for one event. Every event is appended to
 * the event log, so the activity feed is always included. Kinds this build has
 * no screens for (workflows, kinds from a newer backend) only refresh the feed.
 */
export function invalidationsFor(event: Pick<AppEvent, "kind">): QueryKeyPrefix[] {
  return [K.activity, K.system, ...(BY_KIND[event.kind as EventKind] ?? [])];
}

/** Everything event-driven, for when the backend reports that events were dropped. */
export function invalidateAllPrefixes(): QueryKeyPrefix[] {
  return [K.activity, K.system, K.accounts, K.models, K.localProbes, K.usage, K.settings, K.emergencyStop, K.conversations, K.companies, K.org, K.tasks, K.work, K.approvals, K.reviews, K.notifications];
}
