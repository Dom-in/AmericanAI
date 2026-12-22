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
  // Names and recorded use of deleted companies, for Usage, the audit trail and reports.
  deletedCompanies: ["companies", "deleted"] as const,
  usageSummary: (since: string, accountId: string | null) => ["usage", "summary", since, accountId] as const,
  usageBreakdown: (since: string, by: string) => ["usage", "breakdown", since, by] as const,
  usageTimeseries: (since: string, bucket: string) => ["usage", "timeseries", since, bucket] as const,
  activity: ["activity"] as const,
  activityFeed: (kinds: readonly string[], pageSize: number, filters: object = {}) => ["activity", [...kinds].sort().join(","), pageSize, JSON.stringify(filters)] as const,
  // Security-relevant events are recorded in the audit trail as they happen: every event refreshes it.
  auditLog: (filters: unknown) => ["activity", "audit", JSON.stringify(filters)] as const,
  auditIntegrity: ["audit-integrity"] as const,
  settings: ["settings"] as const,
  emergencyStop: ["emergency-stop"] as const,
  system: ["system"] as const,

  companies: ["companies"] as const,
  companyList: ["companies", "list"] as const,
  companyOverview: (id: string) => ["companies", "overview", id] as const,
  companyHandbook: (id: string) => ["companies", "handbook", id] as const,
  // The list of documents; its searches and opened documents sit under it.
  knowledge: (companyId: string) => ["knowledge", companyId] as const,
  knowledgeSearch: (companyId: string, query: string) => ["knowledge", companyId, "search", query] as const,
  knowledgeDocument: (companyId: string, id: string) => ["knowledge", companyId, "document", id] as const,
  companyTemplates: ["company-templates"] as const,
  companyTemplate: (id: string) => ["company-templates", id] as const,
  org: ["org"] as const,
  orgView: (companyId: string, includeRetired: boolean) => ["org", "view", companyId, includeRetired] as const,
  employeeProfile: (id: string) => ["org", "profile", id] as const,
  // Lessons and review numbers change with reviews, which are task changes: those refresh "org".
  /** Fixed rules over these words: the answer never changes. */
  taskKind: (title: string, job: string | null) => ["task-kind", title, job] as const,
  employeeLessons: (id: string) => ["org", "lessons", id] as const,
  companyLearning: (companyId: string) => ["org", "learned", companyId] as const,
  taskLearned: (taskId: string) => ["org", "learned-from", taskId] as const,
  chatLessons: (employeeId: string) => ["org", "chat-lessons", employeeId] as const,
  employeeMemory: (id: string) => ["org", "memory", id] as const,
  employeeReviewStats: (id: string) => ["org", "review-stats", id] as const,
  // Pauses live under "org": work_paused / work_resumed refresh them.
  activePauses: (companyId: string) => ["org", "pauses", companyId] as const,
  pausedEmployees: (companyId: string) => ["org", "paused-employees", companyId] as const,
  pauseHistory: (companyId: string, limit: number) => ["org", "pause-history", companyId, limit] as const,
  tasks: ["tasks"] as const,
  taskList: (filter: unknown) => ["tasks", "list", JSON.stringify(filter)] as const,
  taskBoard: (companyId: string) => ["tasks", "board", companyId] as const,
  taskDetail: (id: string) => ["tasks", "detail", id] as const,
  taskProposals: (companyId: string) => ["tasks", "proposals", companyId] as const,
  taskOverlaps: (companyId: string) => ["tasks", "overlaps", companyId] as const,
  taskReviewWaits: (companyId: string) => ["tasks", "review-waits", companyId] as const,
  // Projects are made of tasks: they live under the tasks prefix, so every task change refreshes them.
  projectList: (companyId: string) => ["tasks", "projects", companyId] as const,
  projectDetail: (id: string) => ["tasks", "project", id] as const,
  // Goals count the tasks working towards them, so they refresh with them too.
  companyGoals: (companyId: string) => ["tasks", "goals", companyId] as const,
  // Planning sessions turn into projects and tasks; they refresh with them.
  planningSessions: (companyId: string) => ["tasks", "planning", companyId] as const,
  planningSession: (id: string) => ["tasks", "planning-session", id] as const,
  // Autopilot progress counts tasks and runs: it refreshes with both.
  autopilot: (companyId: string) => ["tasks", "autopilot", companyId] as const,
  work: ["work"] as const,
  workCounts: ["work", "counts"] as const,
  briefing: ["work", "briefing"] as const,
  // Stop and Start change the flag and pause or start runs; run events refresh "work".
  companyWork: (companyId: string) => ["work", "company", companyId] as const,
  // Finishing a task is a task change, which refreshes "tasks".
  tasksDoneSince: (since: string) => ["tasks", "done-since", since] as const,
  agentRuns: (companyId: string | null) => ["work", "runs", companyId] as const,
  run: (id: string) => ["work", "run", id] as const,
  // Employees change these as they work: every work event refreshes them.
  devWorkspaces: (companyId: string) => ["work", "dev-workspaces", companyId] as const,
  devWorkspace: (companyId: string, id: string) => ["work", "dev-workspace", companyId, id] as const,
  // Not under "work": a list being confirmed must not change by itself.
  devWorkspaceCleanup: (companyId: string, id: string) => ["dev-workspace-cleanup", companyId, id] as const,
  approvals: ["approvals"] as const,
  approvalsPending: (companyId: string | null) => ["approvals", "pending", companyId] as const,
  approvalsDecided: (companyId: string | null) => ["approvals", "decided", companyId] as const,
  reviews: ["reviews"] as const,
  reviewsPending: (companyId: string | null) => ["reviews", "pending", companyId] as const,
  // The review inbox lists held calls and handed-in work: anything that refreshes approvals refreshes "reviews" too.
  reviewInbox: (companyId: string | null) => ["reviews", "inbox", companyId] as const,
  notifications: ["notifications"] as const,
  notificationList: ["notifications", "list"] as const,
  notificationCount: ["notifications", "count"] as const,
  // Backup operations publish no bus events: their mutations refresh these themselves.
  backups: ["backups"] as const,
  backupStatus: ["backups", "status"] as const,
  backupList: ["backups", "list"] as const,
  backupHistory: ["backups", "history"] as const,
  // Reports are computed on request from many tables; the screen has a Refresh button.
  reports: ["reports"] as const,
  session: ["session"] as const,
  // Automation runs announce start, end and when one starts waiting for the owner.
  // MCP and skill changes are made from their screens, which refresh these after each change.
  extensions: ["extensions"] as const,
  mcpServers: ["extensions", "mcp"] as const,
  skillPackages: ["extensions", "skills"] as const,
  extensionGrants: (companyId: string, employeeId: string | null) => ["extensions", "grants", companyId, employeeId] as const,
  automations: ["automations"] as const,
  automationList: ["automations", "list"] as const,
  automationTemplates: ["automations", "templates"] as const,
  automationRuns: (workflowId: string | null) => ["automations", "runs", workflowId] as const,
  automationRun: (runId: string) => ["automations", "run", runId] as const,
  automationApprovals: ["automations", "approvals"] as const,
  automationHealth: ["automations", "health"] as const,
  scheduleCalendar: (from: string, to: string) => ["automations", "calendar", from, to] as const,
  report: (request: unknown) => ["reports", JSON.stringify(request)] as const,
  // AI Resources joins accounts, usage, runs and the fallback order: see RESOURCE_KINDS.
  resources: ["resources"] as const,
  resourcesOverview: (offsetMinutes: number) => ["resources", "overview", offsetMinutes] as const,
  routingPreview: (order: unknown, sample: unknown) => ["resources", "preview", JSON.stringify(order), JSON.stringify(sample)] as const,
  // Prefixes for the integration screens (docs/development/INTEGRATION_PLAN.md §4).
  // `catalog` above is the provider catalogue; the model catalogue has its own prefix.
  budget: ["budget"] as const,
  grants: ["grants"] as const,
  modelCatalog: ["model-catalog"] as const,
  staffing: ["staffing"] as const,
  undo: ["undo"] as const,
  repositories: ["repositories"] as const,
  prereqs: ["prereqs"] as const,
  extAgents: ["ext-agents"] as const,
  checkup: ["checkup"] as const,
  digest: ["digest"] as const,
  // The owner's conversations with employees (api-chat.ts).
  teamChat: ["team-chat"] as const,
  teamChatList: ["team-chat", "list"] as const,
  teamChatPage: (employeeId: string) => ["team-chat", "page", employeeId] as const,
  // Channels, announcements and the record of conversations (api-communication.ts).
  communication: ["communication"] as const,
  communicationList: (query: unknown) => ["communication", "list", JSON.stringify(query)] as const,
  communicationThread: (channelId: string, at: string | null) => ["communication", "thread", channelId, at] as const,
  communicationSearch: (text: string, query: unknown) => ["communication", "search", text, JSON.stringify(query)] as const,
};

export type QueryKeyPrefix = readonly string[];

const K = queryKeys;

// A company's overview counts people and tasks, the briefing lists companies.
// What an employee may do without asking (under "grants") follows its tools, its status and the company's rules.
const ORG_CHANGE: QueryKeyPrefix[] = [K.org, K.companies, K.work, K.teamChatList, K.communication, K.grants];
// A task change can alter the board, a review queue, an employee's open work and the briefing.
const TASK_CHANGE: QueryKeyPrefix[] = [K.tasks, K.reviews, K.work, K.companies, K.org, K.teamChatList];
// A run changing state shows on the task, the employee and the agents screen; the files it changed on Undo changes.
const RUN_CHANGE: QueryKeyPrefix[] = [K.work, K.tasks, K.org, K.companies, K.teamChatList, K.undo];

const BY_KIND: Partial<Record<EventKind, QueryKeyPrefix[]>> = {
  company_created: [K.companies, K.work],
  company_updated: [K.companies, K.work, K.org, K.grants],
  // Its rows are gone from every table: read everything again (`invalidationsFor`).
  company_deleted: [],
  department_created: ORG_CHANGE,
  department_deleted: ORG_CHANGE,
  employee_hired: ORG_CHANGE,
  employee_updated: ORG_CHANGE,
  employee_status_changed: ORG_CHANGE,
  employee_retired: [...ORG_CHANGE, K.tasks],
  // Only a notice, which arrives with `notification_created`.
  orders_in_content: [],
  manager_reassigned: ORG_CHANGE,
  project_created: [K.tasks],
  project_updated: [K.tasks],
  task_created: TASK_CHANGE,
  task_status_changed: TASK_CHANGE,
  task_assigned: TASK_CHANGE,
  // Also carries "work ended" and approval decisions (payload `change`).
  task_updated: [...TASK_CHANGE, K.approvals],
  task_commented: [K.tasks],
  // A task bounced too often is blocked and handed to the owner.
  task_delegation_capped: TASK_CHANGE,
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
  // The loop breaker warns first, then parks the run as blocked.
  agent_loop_detected: RUN_CHANGE,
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
  // MCP configuration changes are announced as settings changes.
  // So is an emergency stop that could not be saved at first.
  settings_changed: [K.settings, K.extensions, K.emergencyStop],
  // Automations create tasks and notifications; their runs show on the Automations screen.
  workflow_triggered: [K.automations],
  workflow_completed: [K.automations, K.tasks, K.notifications],
  workflow_failed: [K.automations, K.tasks, K.notifications],
  // A run is held until the owner answers; the digest lists it under "needs you".
  workflow_needs_approval: [K.automations, K.digest, K.work],
  notification_created: [K.notifications],
  // Stopping pauses runs in flight; releasing lets waiting ones continue.
  emergency_stop: [K.emergencyStop, K.work, K.tasks, K.grants],
  emergency_resume: [K.emergencyStop, K.work, K.tasks, K.grants],
  // Arrives as a notification as well.
  device_stop_incomplete: [K.notifications],
  // Integration kinds (INTEGRATION_PLAN.md §4). "home" is the digest and the
  // briefing (under work); "agents" is the runs screen (work); "employees" and
  // "team" are org; "reviews" are approvals.
  budget_warning: [K.budget, K.digest, K.work],
  budget_blocked: [K.budget, K.digest, K.work],
  budget_incident_resolved: [K.budget, K.digest, K.work],
  work_paused: [K.org, K.companies, K.work],
  work_resumed: [K.org, K.companies, K.work],
  grant_created: [K.grants, K.approvals],
  grant_revoked: [K.grants],
  catalog_models_added: [K.modelCatalog, K.models, K.staffing],
  staffing_changed: [K.staffing, K.org],
  boss_proposal_created: [K.staffing, K.digest],
  // The assistant screen keys its queries under ["work", "assistant"].
  staff_proposal_created: [K.work, K.digest],
  files_restored: [K.undo, K.tasks],
  repo_synced: [K.repositories],
  repo_sync_conflict: [K.repositories, K.tasks],
  ci_status_changed: [K.repositories, K.tasks],
  project_detected: [K.repositories],
  prereq_missing_changed: [K.prereqs],
  prereq_install_status: [K.prereqs],
  external_agent_status_changed: [K.accounts, K.extAgents, K.staffing],
  owner_link_status_changed: [K.settings],
  checkup_completed: [K.checkup, K.digest],
  message_posted: [K.teamChat],
  message_updated: [K.teamChat],
  messages_read: [K.teamChatList],
};

/**
 * Query-key prefixes to invalidate for one event. Every event is appended to
 * the event log, so the activity feed is always included. Kinds this build has
 * no screens for (kinds from a newer backend) only refresh the feed.
 */
export function invalidationsFor(event: Pick<AppEvent, "kind">): QueryKeyPrefix[] {
  if (event.kind === "company_deleted") return invalidateAllPrefixes().filter((p) => p !== K.conversations);
  const byKind = BY_KIND[event.kind as EventKind] ?? [];
  // The review inbox (under "reviews") also lists held tool calls.
  const inbox = byKind.includes(K.approvals) && !byKind.includes(K.reviews) ? [K.reviews] : [];
  return [K.activity, K.system, ...byKind, ...inbox, ...(resourceEvent(event.kind) ? [K.resources] : [])];
}

/** Events that change what AI Resources shows: accounts, models, usage, runs (who uses what) and settings (the fallback order). */
export function resourceEvent(kind: string): boolean {
  return kind.startsWith("account_") || kind.startsWith("model") || kind.startsWith("agent_") || kind === "settings_changed";
}

/** Everything event-driven, for when the backend reports that events were dropped. */
export function invalidateAllPrefixes(): QueryKeyPrefix[] {
  return [K.activity, K.system, K.accounts, K.models, K.localProbes, K.usage, K.settings, K.emergencyStop, K.conversations, K.companies, K.org, K.tasks, K.work, K.approvals, K.reviews, K.notifications, K.backups, K.reports, K.automations, K.extensions, K.resources, K.budget, K.grants, K.modelCatalog, K.staffing, K.undo, K.repositories, K.prereqs, K.extAgents, K.checkup, K.digest, K.teamChat, K.communication];
}
