/**
 * Typed bridge to the Rust backend.
 *
 * Every type here mirrors a serialised Rust type exactly (field names are the
 * Rust field names; enums are serde `snake_case`). The Rust source of each type
 * is named beside it. Nothing else in the app calls `invoke` directly.
 */
import type { AnswerSources } from "./api-knowledge";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import type { ActivityNames } from "./activity";

export type Uuid = string;
/** RFC 3339 UTC timestamp, as chrono serialises `DateTime<Utc>`. */
export type IsoDateTime = string;
export type AccountId = Uuid;
export type ConversationId = Uuid;

// ---- errors (src-tauri/src/error.rs: ApiError) -----------------------------

export type ErrorCode =
  | "not_found"
  | "invalid"
  | "conflict"
  | "permission_denied"
  | "approval_required"
  | "storage"
  | "provider"
  | "internal"
  /** src-tauri ApiError::not_connected: the command exists but its subsystem is not wired yet. */
  | "not_connected";

/** aai-gateway `ProviderError::kind()`, plus kinds added by aai-app's chat service. */
export type FailureKind =
  | "rate_limited"
  | "quota_exhausted"
  | "auth"
  | "model_not_found"
  | "context_too_long"
  | "invalid_request"
  | "server"
  | "network"
  | "timeout"
  | "unsupported"
  | "missing_credential"
  | "decode"
  | "credential_store"
  /** aai-app chat: the router found no usable account and model (cooldown, limit, disabled). */
  | "no_route"
  | "internal";

interface ApiErrorPayload {
  code: ErrorCode;
  message: string;
  provider_kind: FailureKind | null;
  retry_after_secs: number | null;
  /** Dotted translation key (docs/i18n/ERROR_CODES.md); absent for generic errors. */
  key?: string;
  /** Values for the translated text. */
  params?: Record<string, string | number>;
  /** Ids of what a refusal is about, for its button (lib/refusals.ts). Never shown. */
  about?: Record<string, string>;
}

export class AppError extends Error {
  readonly code: ErrorCode;
  readonly providerKind: FailureKind | null;
  readonly retryAfterSecs: number | null;
  readonly key: string | null;
  readonly params: Record<string, string | number>;
  readonly about: Record<string, string>;

  constructor(payload: ApiErrorPayload) {
    super(payload.message);
    this.name = "AppError";
    this.code = payload.code;
    this.providerKind = payload.provider_kind;
    this.retryAfterSecs = payload.retry_after_secs;
    this.key = payload.key ?? null;
    this.params = payload.params ?? {};
    this.about = payload.about ?? {};
  }
}

function isApiErrorPayload(value: unknown): value is ApiErrorPayload {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { code?: unknown }).code === "string" &&
    typeof (value as { message?: unknown }).message === "string"
  );
}

/** Normalise anything a command can reject with into an `AppError`. */
export function toAppError(value: unknown): AppError {
  if (value instanceof AppError) return value;
  if (isApiErrorPayload(value)) {
    return new AppError({
      code: value.code,
      message: value.message,
      provider_kind: value.provider_kind ?? null,
      retry_after_secs: value.retry_after_secs ?? null,
      key: typeof value.key === "string" ? value.key : undefined,
      params: typeof value.params === "object" && value.params !== null ? value.params : undefined,
      about: typeof value.about === "object" && value.about !== null ? value.about : undefined,
    });
  }
  // Tauri itself rejected the call (bad arguments, missing permission, no backend).
  const message = typeof value === "string" ? value : value instanceof Error ? value.message : "Unknown error";
  return new AppError({ code: "internal", message, provider_kind: null, retry_after_secs: null });
}

/** True when running inside the desktop shell (false in a plain browser tab). */
export const hasBackend = (): boolean => isTauri();

/** Invoke a backend command; rejections become `AppError`. Used by the `api-*.ts` modules. */
export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw toAppError(e);
  }
}

// ---- provider catalogue (aai-gateway/src/catalog.rs) -----------------------

/**
 * aai-gateway `ProviderKind` serde names, in `ProviderKind::ALL` order (73 kinds).
 * The type stays open: a newer backend may send a kind this build does not list.
 */
export const KNOWN_PROVIDER_KINDS = [
  "anthropic",
  "open_ai",
  "gemini",
  "xai",
  "deep_seek",
  "mistral",
  "open_router",
  "together",
  "fireworks",
  "groq",
  "perplexity",
  "cohere",
  "hugging_face",
  "ollama",
  "lm_studio",
  "llama_cpp",
  "local_ai",
  "vllm",
  "custom",
  "mock",
  "azure_foundry",
  "ai21",
  "bedrock",
  "watsonx",
  "nvidia_nim",
  "nvidia_nim_self_hosted",
  "cerebras",
  "deepinfra",
  "novita",
  "sambanova",
  "hyperbolic",
  "siliconflow",
  "baidu_qianfan",
  "alibaba_model_studio",
  "tencent_hunyuan",
  "zai",
  "moonshot",
  "minimax",
  "aiml_api",
  "vercel_ai_gateway",
  "litellm",
  "cloudflare_workers_ai",
  "baseten",
  "jan",
  "gpt4all",
  "meta_model_api",
  "nebius",
  "scaleway",
  "ovhcloud",
  "ionos",
  "upstage",
  "reka",
  "featherless",
  "chutes",
  "friendli",
  "nscale",
  "venice",
  "requesty",
  "stepfun",
  "pollinations",
  "parasail",
  "inference_net",
  "nano_gpt",
  "gmi_cloud",
  "volcengine_ark",
  "llamafile",
  "koboldcpp",
  "text_generation_webui",
  "docker_model_runner",
  "lemonade",
  "foundry_local",
  "chat_gpt_plan",
  "paired_device",
] as const;

export type KnownProviderKind = (typeof KNOWN_PROVIDER_KINDS)[number];
export type ProviderKind = KnownProviderKind | (string & {});

/** Another computer of the owner's. It is linked on the Bridge Network page, never added by hand. */
export const PAIRED_DEVICE = "paired_device" satisfies KnownProviderKind;

/** aai-gateway `Protocol`; open for the same reason. */
export type Protocol = "open_ai_chat" | "anthropic_messages" | "ollama" | "bedrock" | "watsonx" | "mock" | (string & {});

export interface ProviderDescriptor {
  kind: ProviderKind;
  name: string;
  protocol: Protocol;
  default_base_url: string | null;
  requires_api_key: boolean;
  /** Runs on the user's own hardware: no per-token charge. */
  local: boolean;
  notes: string;
}

// ---- accounts (aai-gateway/src/accounts.rs, gateway.rs) --------------------

export type AuthMethod = "api_key" | "none" | "oauth";
export type HealthStatus = "unknown" | "healthy" | "degraded" | "unavailable";

export interface AccountHealth {
  status: HealthStatus;
  last_success_at: IsoDateTime | null;
  last_error_at: IsoDateTime | null;
  last_error_kind: FailureKind | null;
  last_error: string | null;
  consecutive_failures: number;
  /** The account is cooling down and will not be used before this time. */
  unavailable_until: IsoDateTime | null;
}

export interface ProviderAccount {
  id: AccountId;
  provider: ProviderKind;
  display_name: string;
  auth_method: AuthMethod;
  base_url: string | null;
  /** Whether a key is stored. The key itself is never sent to the UI. */
  has_secret: boolean;
  account_group: string | null;
  /** Lower is preferred. */
  priority: number;
  enabled: boolean;
  monthly_limit_usd: number | null;
  /** Model to prefer on this account; `null` lets the router choose. */
  default_model: string | null;
  health: AccountHealth;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** `NewAccount`. `api_key` is write-only: it goes to the OS credential store. */
export interface NewAccount {
  provider: ProviderKind;
  display_name: string;
  base_url?: string | null;
  api_key?: string | null;
  account_group?: string | null;
  priority?: number | null;
  monthly_limit_usd?: number | null;
}

/**
 * `AccountPatchInput`. Omit a field to leave it unchanged; pass `null` on a
 * nullable field to clear it.
 */
export interface AccountPatch {
  display_name?: string;
  base_url?: string | null;
  api_key?: string;
  account_group?: string | null;
  priority?: number;
  enabled?: boolean;
  monthly_limit_usd?: number | null;
  default_model?: string | null;
}

export interface DiscoveryReport {
  account_id: AccountId;
  models_found: number;
}

// ---- models (aai-gateway/src/types.rs, registry.rs; aai-app/src/models.rs) --

export type Support = "yes" | "no" | "unknown";

export interface Capabilities {
  streaming: Support;
  tools: Support;
  vision: Support;
  structured_output: Support;
  embeddings: Support;
  audio_input: Support;
  reasoning: Support;
}

export type CapabilityKey = keyof Capabilities;

export type InfoSource = "provider" | "user" | "local" | "unknown";

export interface Pricing {
  /** USD per million input tokens. */
  input_per_mtok: number;
  /** USD per million output tokens. */
  output_per_mtok: number;
  source: InfoSource;
}

export interface ModelInfo {
  model_id: string;
  display_name: string;
  context_window: number | null;
  max_output_tokens: number | null;
  capabilities: Capabilities;
  pricing: Pricing | null;
  size_bytes: number | null;
  /** Free-form provider details (family, quantisation, parameter size...). */
  details: unknown;
}

export interface ModelOverrides {
  display_name: string | null;
  context_window: number | null;
  capabilities: Capabilities | null;
  pricing: Pricing | null;
  /** Excluded from routing and from the model picker. */
  disabled: boolean;
  strengths: string[];
  /** 1 (light) to 5 (frontier). */
  tier: number | null;
}

/** `ModelEntry`: a `RegisteredModel` flattened together with its account. */
export interface ModelEntry {
  account_id: AccountId;
  /** Provider-reported info with user overrides already applied. */
  info: ModelInfo;
  overrides: ModelOverrides;
  /** Present in the account's most recent listing. */
  available: boolean;
  discovered_at: IsoDateTime;
  last_verified_at: IsoDateTime | null;
  account_name: string;
  provider: ProviderKind;
  provider_name: string;
  local: boolean;
  account_enabled: boolean;
}

/** `LocalProbe` (aai-app/src/local.rs). */
export interface LocalProbe {
  provider: ProviderKind;
  provider_name: string;
  base_url: string;
  reachable: boolean;
  models: string[];
  latency_ms: number;
  error: string | null;
  existing_account_ids: AccountId[];
  shares_default_url_with: ProviderKind[];
}

// ---- conversations and chat (aai-app/src/conversations.rs, chat.rs) --------

export type Role = "user" | "assistant" | "tool";
export type StopReason = "end_turn" | "max_tokens" | "tool_use" | "content_filter" | "other";

/** Provider-neutral content part (`ContentPart`, tagged by `type`). */
export type ContentPart =
  | { type: "text"; text: string }
  | { type: "image"; media_type: string; data: string }
  | { type: "tool_call"; id: string; name: string; arguments: unknown }
  | { type: "tool_result"; call_id: string; content: string; is_error: boolean };

export interface Conversation {
  id: ConversationId;
  title: string;
  system_prompt: string | null;
  /** Selection for the next turn; may point at an account that no longer exists. */
  account_id: AccountId | null;
  model_id: string | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  message_count: number;
}

export interface NewConversation {
  title?: string | null;
  system_prompt?: string | null;
  account_id?: AccountId | null;
  model_id?: string | null;
}

export interface ReplyMeta {
  account_id: AccountId;
  account_name: string;
  provider: ProviderKind;
  model_id: string;
  input_tokens: number | null;
  output_tokens: number | null;
  /** `null` when pricing or token counts are unknown. Never estimated. */
  cost_usd: number | null;
  pricing_source: InfoSource | null;
  latency_ms: number;
  stop_reason: StopReason | null;
  /** Stopped before the provider finished: content is partial, usage unreported. */
  cancelled: boolean;
  /** "account / model" the turn was first routed to, when the router fell back to another. */
  fallback_from?: string | null;
}

export type FailureClass = "transient" | "account_unavailable" | "model_incompatible" | "fatal";

export interface TurnError {
  kind: FailureKind;
  class: FailureClass;
  message: string;
  retry_after_secs: number | null;
}

export interface ConversationMessage {
  id: Uuid;
  conversation_id: ConversationId;
  seq: number;
  role: Role;
  content: ContentPart[];
  created_at: IsoDateTime;
  reply: ReplyMeta | null;
  error: TurnError | null;
}

export interface ConversationThread {
  conversation: Conversation;
  messages: ConversationMessage[];
}

export interface TurnRequest {
  /** Caller-chosen id, used to cancel the turn. */
  request_id: string;
  conversation_id: ConversationId;
  /** New user message, or `null` to regenerate the reply to the last one. */
  text: string | null;
  account_id: AccountId;
  model_id: string;
  /** Ids of stored files that go with the new message (`api-attachments.ts`). */
  attachments?: string[];
  /** The owner was shown that files already in the chat go to this account for the first time. */
  older_files_ok?: boolean;
}

export type CancelReason = "user" | "emergency_stop";

export type TurnEvent =
  | { type: "started"; conversation: Conversation; user_message: ConversationMessage | null }
  | { type: "delta"; text: string }
  | { type: "completed"; message: ConversationMessage }
  | { type: "failed"; message: ConversationMessage }
  | { type: "cancelled"; message: ConversationMessage; reason: CancelReason };

// ---- usage (aai-gateway/src/usage.rs; aai-app/src/analytics.rs) ------------

export interface UsageSummary {
  requests: number;
  failures: number;
  input_tokens: number;
  output_tokens: number;
  /** Sum of the costs that are known. */
  known_cost_usd: number;
  /** Successful requests whose cost is unknown (no pricing for the model). */
  requests_with_unknown_cost: number;
}

export interface UsageBreakdown {
  /** Account id or model id, depending on the grouping. */
  key: string;
  summary: UsageSummary;
}

export type UsageGroup = "account" | "model" | "employee";
export type Bucket = "hour" | "day";

export interface UsagePoint {
  /** Local bucket start: `YYYY-MM-DD` or `YYYY-MM-DDTHH:00`. */
  bucket: string;
  summary: UsageSummary;
}

// ---- events and activity (aai-core/src/event.rs; aai-app/src/activity.rs) --

export const EVENT_KINDS = [
  "company_created",
  "company_updated",
  "company_deleted",
  "department_created",
  "department_deleted",
  "employee_hired",
  "employee_updated",
  "employee_status_changed",
  "employee_retired",
  "project_created",
  "project_updated",
  "task_created",
  "task_status_changed",
  "task_assigned",
  "account_connected",
  "account_updated",
  "account_removed",
  "account_health_changed",
  "models_discovered",
  "model_request_completed",
  "model_fallback",
  "settings_changed",
  "emergency_stop",
  "emergency_resume",
  "device_stop_incomplete",
  "agent_started",
  "agent_resumed",
  "agent_status_changed",
  "agent_completed",
  "agent_failed",
  "agent_paused",
  "agent_blocked",
  "agent_requested_help",
  "agent_handover",
  "agent_model_switched",
  "agent_recovered",
  "agent_loop_detected",
  "orders_in_content",
  "manager_reassigned",
  "task_updated",
  "task_commented",
  "task_delegation_capped",
  "milestone_created",
  "milestone_reached",
  "workflow_triggered",
  "workflow_completed",
  "workflow_failed",
  "workflow_needs_approval",
  "notification_created",
  "budget_warning",
  "budget_blocked",
  "budget_incident_resolved",
  "work_paused",
  "work_resumed",
  "grant_created",
  "grant_revoked",
  "catalog_models_added",
  "staffing_changed",
  "boss_proposal_created",
  "staff_proposal_created",
  "files_restored",
  "repo_synced",
  "repo_sync_conflict",
  "ci_status_changed",
  "project_detected",
  "prereq_missing_changed",
  "prereq_install_status",
  "external_agent_status_changed",
  "owner_link_status_changed",
  "checkup_completed",
  "message_posted",
  "message_updated",
  "messages_read",
] as const;

/** Kinds this build knows. The backend enum grows; unknown kinds still display (see `AppEvent.kind`). */
export type EventKind = (typeof EVENT_KINDS)[number];

export interface AppEvent {
  id: Uuid;
  /** Usually an `EventKind`; a newer backend may send kinds this build does not list. */
  kind: EventKind | (string & {});
  at: IsoDateTime;
  summary: string;
  payload: unknown;
}

export interface ActivityCursor {
  at: IsoDateTime;
  id: Uuid;
}

export interface ActivityQuery {
  limit?: number | null;
  before?: ActivityCursor | null;
  /** Empty means every kind. */
  kinds?: EventKind[];
  /** Events about this company, its employees or its tasks. */
  company?: CompanyId | null;
  /** Events naming this employee as subject or assignee. */
  employee?: EmployeeId | null;
  task?: TaskId | null;
  /** Inclusive lower bound on the event time. */
  since?: IsoDateTime | null;
}

export interface ActivityPage {
  events: AppEvent[];
  next: ActivityCursor | null;
  /** aai-app `ActivityNames` (mirrored in `lib/activity.ts`). */
  names: ActivityNames;
}

// ---- organisation (aai-org: model/*.rs, hierarchy.rs, templates/mod.rs) -----

export type CompanyId = Uuid;
export type DepartmentId = Uuid;
export type EmployeeId = Uuid;
export type TaskId = Uuid;
export type ProjectId = Uuid;
export type RunId = Uuid;
export type ApprovalId = Uuid;

/** aai-core `RiskLevel`. */
export type RiskLevel = "low" | "medium" | "high" | "critical";
/** aai-core `ApprovalPolicy`. */
export type ApprovalPolicy = "always_ask" | "ask_for_high_risk" | "allow_within_limits";
export type RoleKind = "ceo" | "director" | "manager" | "specialist";

export const EMPLOYMENT_STATUSES = ["available", "working", "planning", "waiting", "blocked", "reviewing", "on_break", "suspended", "offline", "retired"] as const;
export type EmploymentStatus = (typeof EMPLOYMENT_STATUSES)[number];

export interface CompanyPolicy {
  max_employees: number;
  max_employees_per_department: number;
  recruitment_requires_approval: boolean;
  max_concurrent_working: number;
  allowed_tools: string[];
  approval_policy: ApprovalPolicy;
  /** Tasks predicted to change the same files: one after the other, or at once with a warning. */
  parallel_overlap: OverlapMode;
  /** Hold new task starts while this many items (1 to 50) wait for review; null = off (the default). */
  review_backlog_limit?: number | null;
}

/** Largest review-backlog limit (aai-org `MAX_REVIEW_BACKLOG_LIMIT`). */
export const MAX_REVIEW_BACKLOG_LIMIT = 50;

/** `ReviewWait`: a task whose start waits because the owner's review queue is at the company's limit. */
export interface ReviewWait {
  task_id: TaskId;
  task_title: string;
  company_id: CompanyId;
  /** `start_refused`: there is room for reviews, but `reason` stopped the start. `owner_start`: held at the emergency stop, starts only with `workStartHeld`. */
  cause: "review_queue" | "start_refused" | "owner_start";
  limit: number;
  waiting_for_review: number;
  reason: string;
  since: IsoDateTime;
}

export type OverlapMode = "serialize" | "warn";

export type OverlapKind = "held" | "owner_start" | "warned" | "running_together" | "write_held" | "write_warned" | "delete_refused";

/** Two tasks expected (or found) to change the same files or modules. */
export interface OverlapNotice {
  company_id: CompanyId;
  task_id: TaskId;
  other_task_id: TaskId;
  other_title: string;
  kind: OverlapKind;
  files: string[];
  modules: string[];
  reason: string;
  at: string;
}

export interface Company {
  id: CompanyId;
  name: string;
  description: string;
  mission: string;
  monthly_budget_usd: number | null;
  policy: CompanyPolicy;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** `NewCompany` (`#[serde(default)]`: every field optional except what the crate validates). */
export interface NewCompany {
  name: string;
  description?: string;
  mission?: string;
  monthly_budget_usd?: number | null;
}

export interface CompanyPatch {
  name?: string;
  description?: string;
  mission?: string;
  monthly_budget_usd?: number | null;
  /** Replaces the whole policy. */
  policy?: CompanyPolicy;
}

export interface TemplateOptions {
  name?: string | null;
  description?: string | null;
  mission?: string | null;
  monthly_budget_usd?: number | null;
}

export interface Department {
  id: DepartmentId;
  company_id: CompanyId;
  parent_id: DepartmentId | null;
  name: string;
  description: string;
  head_id: EmployeeId | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export interface NewDepartment {
  company_id: CompanyId;
  parent_id?: DepartmentId | null;
  name: string;
  description?: string;
}

export interface Skill {
  name: string;
  /** 1 to 5. */
  level: number;
}

export interface Personality {
  communication_style: string;
  traits: string[];
}

export interface ModelPolicy {
  preferred_tier: number;
  requires_tools: boolean;
  requires_vision: boolean;
  requires_long_context: boolean;
  preferred_models: string[];
  max_cost_per_task_usd: number | null;
  allow_local_only: boolean;
}

export interface EmployeeProfile {
  personality: Personality;
  skills: Skill[];
  responsibilities: string[];
  tool_permissions: string[];
  model_policy: ModelPolicy;
  decision_authority: RiskLevel;
  dotted_line_departments: DepartmentId[];
  avatar: string;
}

export interface Employee {
  id: EmployeeId;
  company_id: CompanyId;
  department_id: DepartmentId | null;
  manager_id: EmployeeId | null;
  name: string;
  title: string;
  role_kind: RoleKind;
  description: string;
  status: EmploymentStatus;
  profile: EmployeeProfile;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  last_active_at: IsoDateTime | null;
}

export interface NewEmployee {
  company_id: CompanyId;
  department_id?: DepartmentId | null;
  manager_id?: EmployeeId | null;
  name: string;
  title: string;
  role_kind?: RoleKind;
  description?: string;
  profile?: Partial<EmployeeProfile>;
}

export interface EmployeePatch {
  name?: string;
  title?: string;
  description?: string;
  /** When they ask the owner; never looser than the company. */
  approval_policy?: ApprovalPolicy;
}

/** An employee whose job is gone: the owner decides when they ask (aai-app jobs/kept_rules.rs). */
export interface UnclearJobRule {
  employee_id: EmployeeId;
  employee_name: string;
  company_name: string;
  job: string;
  company_approval_policy: ApprovalPolicy;
}

export interface EmployeeSummary {
  id: EmployeeId;
  name: string;
  title: string;
  role_kind: RoleKind;
  status: EmploymentStatus;
  department_id: DepartmentId | null;
  department_name: string | null;
  manager_id: EmployeeId | null;
  avatar: string;
}

export interface OrgNode {
  employee: EmployeeSummary;
  /** Everyone below this person, at any depth. */
  span: number;
  reports: OrgNode[];
}

export interface DepartmentSummary {
  id: DepartmentId;
  name: string;
  parent_id: DepartmentId | null;
  head_id: EmployeeId | null;
  headcount: number;
}

export interface OrgChart {
  company_id: CompanyId;
  company_name: string;
  headcount: number;
  roots: OrgNode[];
  departments: DepartmentSummary[];
}

export interface CompanyStats {
  company_id: CompanyId;
  headcount: number;
  retired: number;
  departments: number;
  by_status: Partial<Record<EmploymentStatus, number>>;
  by_role: Partial<Record<RoleKind, number>>;
  by_department: { department_id: DepartmentId | null; name: string; headcount: number }[];
  open_positions: number;
}

export interface RoleTemplate {
  name?: string | null;
  title: string;
  role_kind: RoleKind;
  description: string;
  skills: Skill[];
  responsibilities: string[];
  personality: Personality;
  tool_permissions: string[];
  model_policy: ModelPolicy;
  decision_authority: RiskLevel;
}

export interface DepartmentTemplate {
  name: string;
  description: string;
  head: RoleTemplate;
  members: RoleTemplate[];
  sub_departments?: DepartmentTemplate[];
}

export interface CompanyTemplate {
  id: string;
  name: string;
  /** One plain word for the picker's picture (see features/companies/TemplateIcon); empty when unknown. */
  icon?: string;
  description: string;
  mission: string;
  /** First tasks the owner could give the new company. */
  starter_tasks?: string[];
  ceo: RoleTemplate;
  departments: DepartmentTemplate[];
}

export interface TemplateSummary {
  id: string;
  name: string;
  icon?: string;
  description: string;
  starter_tasks?: string[];
  headcount: number;
  departments: string[];
}

export interface InstantiatedCompany {
  company: Company;
  departments: Department[];
  employees: Employee[];
}

// ---- tasks (aai-tasks: model.rs, status.rs, board.rs, service/*.rs) ---------

export const TASK_STATUSES = ["backlog", "planned", "ready", "assigned", "in_progress", "waiting", "blocked", "reviewing", "testing", "completed", "failed", "cancelled", "paused"] as const;
export type TaskStatus = (typeof TASK_STATUSES)[number];
export const PRIORITIES = ["low", "normal", "high", "critical"] as const;
export type Priority = (typeof PRIORITIES)[number];
export const TASK_CATEGORIES = ["feature", "bug", "improvement", "research", "tech_debt", "infrastructure", "documentation", "testing", "release", "writing", "design", "communication", "analysis", "other"] as const;
export type TaskCategory = (typeof TASK_CATEGORIES)[number];
/** aai-tasks `KindSuggestion`: fixed rules over the words of the title, or else of the job title. */
export interface KindSuggestion {
  category: TaskCategory;
  from: "title" | "job";
}

/** `Actor` (tagged `kind`, content `id`). */
export type Actor = { kind: "owner" } | { kind: "system" } | { kind: "employee"; id: EmployeeId };

export interface StatusReason {
  source: "manual" | "dependency" | "parent";
  message: string;
}

export interface TaskSpec {
  kind: string | null;
  acceptance_criteria: string[];
  required_skills: string[];
  required_tools: string[];
  required_capabilities: string[];
  estimated_effort: number | null;
  budget_usd: number | null;
  model_policy: unknown;
  attachments: { name: string; location: string; media_type?: string | null }[];
}

export type EvidenceKind = "test" | "review" | "artifact" | "measurement" | "manual";

export interface Evidence {
  criterion_index?: number | null;
  kind: EvidenceKind;
  description: string;
  passed: boolean;
  verified_by?: EmployeeId | null;
  reference?: string | null;
}

export interface TaskResult {
  summary: string;
  deliverables: { name: string; kind: string; location: string }[];
  evidence: Evidence[];
  test_results: { passed: number; failed: number; skipped: number; details: string | null } | null;
  failure: { category: string; message: string } | null;
  completion_report: { summary: string; what_changed: string[]; how_verified: string[]; follow_ups: string[] } | null;
}

export interface ProgressNote {
  text: string;
  by: Actor;
  at: IsoDateTime;
  /** Written by the employee itself: a claim, not verified evidence. */
  self_reported: boolean;
}

export interface Task {
  id: TaskId;
  company: CompanyId;
  project: ProjectId | null;
  parent: TaskId | null;
  department: DepartmentId | null;
  assignee: EmployeeId | null;
  title: string;
  description: string;
  priority: Priority;
  status: TaskStatus;
  status_reason: StatusReason | null;
  spec: TaskSpec;
  result: TaskResult | null;
  deadline: IsoDateTime | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  completed_at: IsoDateTime | null;
  /** `MilestoneId`: the roadmap milestone the task counts towards. */
  milestone: Uuid | null;
  category: TaskCategory;
  phase: string | null;
  responsible_manager: EmployeeId | null;
  progress_note: ProgressNote | null;
  started_at: IsoDateTime | null;
  status_changed_at: IsoDateTime | null;
  rank: number;
}

export interface NewTask {
  company: CompanyId;
  assignee?: EmployeeId | null;
  department?: DepartmentId | null;
  title: string;
  description?: string;
  priority?: Priority;
  status?: TaskStatus | null;
  spec?: Partial<TaskSpec>;
  deadline?: IsoDateTime | null;
  dependencies?: TaskId[];
  category?: TaskCategory;
  project?: ProjectId | null;
  /** `MilestoneId`: a milestone of the same company (and project, when it has one). */
  milestone?: Uuid | null;
}

/** `TaskPatchInput` (src-tauri/src/commands/tasks.rs). Omit to leave unchanged; `null` clears a clearable field. */
export interface TaskPatch {
  title?: string;
  description?: string;
  priority?: Priority;
  spec?: TaskSpec;
  deadline?: IsoDateTime | null;
  department?: DepartmentId | null;
  category?: TaskCategory;
}

/** `TaskFilter` (`#[serde(default)]`). */
export interface TaskFilter {
  company?: CompanyId | null;
  project?: ProjectId | null;
  statuses?: TaskStatus[];
  assignee?: EmployeeId | null;
  unassigned_only?: boolean;
  priorities?: Priority[];
  text?: string | null;
}

export interface TaskSummary {
  id: TaskId;
  title: string;
  status: TaskStatus;
  priority: Priority;
  assignee: EmployeeId | null;
}

/** `ColumnKey` (tagged `kind`, content `value`). */
export type ColumnKey = { kind: "core"; value: TaskStatus } | { kind: "phase"; value: string } | { kind: "custom"; value: string };

export interface BoardColumn {
  key: ColumnKey;
  name: string;
  colour: string | null;
  maps_to: TaskStatus;
  phase: string | null;
  order: number;
  builtin: boolean;
}

export interface BoardLane {
  column: BoardColumn;
  tasks: Task[];
}

export interface Board {
  company: CompanyId;
  project: ProjectId | null;
  lanes: BoardLane[];
}

export interface StatusChange {
  task: TaskId;
  from: TaskStatus;
  to: TaskStatus;
  reason: string | null;
}

export interface UnverifiedCriterion {
  index: number;
  criterion: string;
  problem: "no_evidence" | "failing_evidence";
}

export interface MoveRefusal {
  kind: string;
  message: string;
  task: TaskId;
  from: TaskStatus;
  to: TaskStatus | null;
  allowed: TaskStatus[];
  blocking_tasks: TaskSummary[];
  unverified_criteria: UnverifiedCriterion[];
  open_subtasks: TaskSummary[];
  required_role: string | null;
}

/** `MoveOutcome` (tagged `outcome`; `Refused` flattens its `MoveRefusal`). */
export type MoveOutcome =
  | { outcome: "moved"; task: Task; side_effects: StatusChange[] }
  | { outcome: "unchanged"; task: Task }
  | { outcome: "requires_interrupt"; task: TaskId; assignee: EmployeeId | null; from: TaskStatus; requested: ColumnKey }
  | ({ outcome: "refused" } & MoveRefusal);

export interface Transition {
  to: TaskStatus;
  reason?: string | null;
  result?: TaskResult | null;
}

export interface TransitionOutcome {
  task: Task;
  side_effects: StatusChange[];
}

export interface TaskProgress {
  task: TaskId;
  /** Derived by aai-tasks from subtasks or verified criteria; `null` when there is nothing to derive it from. */
  percent: number | null;
  basis: "status" | "subtasks" | "criteria";
  done: number;
  total: number;
  self_reported_note: ProgressNote | null;
}

export interface TaskDetail {
  task: Task;
  dependencies: TaskSummary[];
  dependents: TaskSummary[];
  subtasks: TaskSummary[];
  blocking: TaskId[];
  unverified_criteria: UnverifiedCriterion[];
  verified: boolean;
  progress: TaskProgress;
  column: ColumnKey;
  actual_seconds: number;
}

export interface TimelineEntry {
  at: IsoDateTime;
  kind: string;
  summary: string;
  actor: Actor | null;
  payload: unknown;
  source: "status_history" | "event_log";
}

export interface TaskCounts {
  total: number;
  by_status: Partial<Record<TaskStatus, number>>;
  completed: number;
  remaining: number;
  failed: number;
  blocked: number;
  cancelled: number;
  in_flight: number;
  overdue: number;
  verified_completions: number;
  unverified_completions: number;
  paused: number;
}

export interface CompanyTaskStats {
  company: CompanyId;
  counts: TaskCounts;
  completion: { percent: number; basis: "effort" | "task_count"; done: number; total: number } | null;
  ready_unassigned: number;
  computed_at: IsoDateTime;
}

export interface EmployeeWorkload {
  employee: EmployeeId;
  active: number;
  assigned: number;
  in_progress: number;
  reviewing: number;
  testing: number;
  waiting: number;
  blocked: number;
  completed: number;
  failed: number;
  overdue: number;
}

export interface ProposedAssignment {
  task: TaskId;
  employee: EmployeeId;
  /** Share of the task's required skills the employee has, 0 to 1. */
  skill_coverage: number;
  missing_skills: string[];
  load_after: number;
  max_concurrent_tasks: number;
}

// ---- agent runs (aai-runtime: status.rs, handover.rs, state.rs, store.rs) ---

export const AGENT_STATUSES = [
  "idle",
  "available",
  "planning",
  "researching",
  "working",
  "coding",
  "testing",
  "reviewing",
  "waiting_for_agent",
  "waiting_for_resources",
  "waiting_for_approval",
  "paused",
  "switching_model",
  "recovering",
  "blocked",
  "completed",
  "failed",
] as const;
export type AgentStatus = (typeof AGENT_STATUSES)[number];

export interface ModelRef {
  account_id: AccountId;
  model_id: string;
  provider: string;
  context_window: number | null;
}

export type HandoverReason =
  | { type: "usage_limit"; detail: string }
  | { type: "provider_unavailable"; detail: string }
  | { type: "model_incompatible"; detail: string }
  | { type: "interrupted" }
  | { type: "paused" }
  | { type: "reassigned"; detail: string };

export interface HandoverReport {
  run_id: RunId;
  agent_id: EmployeeId;
  agent_name: string;
  agent_role: string;
  from_model: ModelRef | null;
  task_id: TaskId | null;
  objective: string;
  status: AgentStatus;
  reason: HandoverReason;
  last_completed_action: string | null;
  work_completed: string[];
  files_modified: string[];
  discoveries: string[];
  decisions: string[];
  blockers: string[];
  pending_operations: string[];
  uncertain_operations: string[];
  next_recommended_action: string | null;
  steps_taken: number;
  at: IsoDateTime;
}

export interface ProgressNotes {
  completed: string[];
  decisions: string[];
  findings: string[];
  files_modified: string[];
  blockers: string[];
  pending: string[];
  next_action: string | null;
}

export type ToolEffect = "read" | "write" | "external";

export interface ToolExecution {
  run_id: RunId;
  call_id: string;
  tool: string;
  arguments: unknown;
  effect: ToolEffect;
  status: "started" | "succeeded" | "failed" | "uncertain" | "awaiting_approval" | "cancelled";
  result: { content: string; is_error: boolean; files_modified?: string[] } | null;
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
}

// ---- tools and approvals (aai-tools: approval.rs, audit.rs, output.rs) ------

export type ApprovalStatus = "pending" | "approved" | "rejected" | "executed";

/** Why a call is held by the check for secrets in what employees send out. Never the secret. */
export interface OutgoingHold {
  /** e.g. `github_token`, `stored_credential`. */
  kinds: string[];
  /** Where it was going; null when that is not known. */
  destination: string | null;
}

export interface ApprovalRequest {
  id: ApprovalId;
  tool: string;
  tool_version: string;
  /** The exact arguments the tool will run with if approved. */
  arguments: unknown;
  args_digest: string;
  summary: string;
  risk: RiskLevel;
  effect: ToolEffect;
  run_id: RunId;
  employee_id: EmployeeId;
  task_id: TaskId | null;
  company_id: CompanyId | null;
  workspace_root: string;
  status: ApprovalStatus;
  decided_by: string | null;
  decision_note: string | null;
  outcome: string | null;
  created_at: IsoDateTime;
  decided_at: IsoDateTime | null;
  executed_at: IsoDateTime | null;
  /** Set when the call would send out a secret; `arguments` then lack it. */
  outgoing?: OutgoingHold | null;
}

export interface ToolResult {
  invocation_id: Uuid;
  tool: string;
  status: "success" | "error" | "denied" | "approval_pending";
  content: string;
  data: unknown;
  files_modified: string[];
  untrusted: boolean;
  truncated: boolean;
  error: { code: string; message: string } | null;
  approval_id: ApprovalId | null;
  duration_ms: number;
}

export type AuditDecision = "allowed" | "approved" | "approval_required" | "denied_permission" | "denied_policy" | "denied_approval" | "invalid_arguments" | "unknown_tool";
export type AuditOutcome = "started" | "success" | "error" | "timeout" | "cancelled" | "pending_approval" | "not_run";

export interface AuditRecord {
  id: Uuid;
  at: IsoDateTime;
  run_id: RunId;
  employee_id: EmployeeId;
  task_id: TaskId | null;
  company_id: CompanyId | null;
  tool: string;
  tool_version: string | null;
  args_digest: string;
  summary: string;
  risk: RiskLevel | null;
  effect: ToolEffect | null;
  decision: AuditDecision;
  outcome: AuditOutcome;
  error_code: string | null;
  error: string | null;
  approval_id: ApprovalId | null;
  files_modified: string[];
  output_bytes: number;
  truncated: boolean;
  duration_ms: number;
}

// ---- work and read models (aai-app/src/work.rs, views.rs) -------------------

export interface ActiveWork {
  task_id: TaskId;
  task_title: string;
  company_id: CompanyId;
  employee_id: EmployeeId | null;
  started_at: IsoDateTime;
  stop_requested: boolean;
}

export interface WorkError {
  task_id: TaskId;
  at: IsoDateTime;
  code: string;
  message: string;
}

export interface RecoveredRun {
  run_id: RunId;
  task_id: TaskId | null;
  employee_id: EmployeeId;
  employee_name: string;
  objective: string;
  resumed: boolean;
  not_resumed_reason: string | null;
}

export interface RecoveryReport {
  interrupted: RecoveredRun[];
  readiness_changes: number;
}

export interface ResumeAttempt {
  run_id: RunId;
  task_id: TaskId | null;
  started: boolean;
  error: string | null;
}

export interface ApprovalOutcome {
  request: ApprovalRequest;
  /** What the tool returned, when the call was approved and ran. */
  result: ToolResult | null;
  /** Whether the employee's run was continued with the decision. */
  resumed: boolean;
  not_resumed_reason: string | null;
}

export interface CriterionVerdict {
  index: number;
  note?: string | null;
}

export interface RunSummary {
  id: RunId;
  employee_id: EmployeeId;
  employee_name: string;
  employee_title: string;
  company_id: CompanyId | null;
  task_id: TaskId | null;
  task_title: string | null;
  status: AgentStatus;
  status_reason: string | null;
  current_model: ModelRef | null;
  steps: number;
  model_switches: number;
  input_tokens: number;
  output_tokens: number;
  last_completed_action: string | null;
  next_action: string | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  finished_at: IsoDateTime | null;
  /** A worker in this process is driving the run right now. */
  executing: boolean;
  stop_requested: boolean;
  /** The question to the owner the run waits for, if it asked one (`api-questions`). */
  question_id?: string | null;
}

export interface TaskBrief {
  id: TaskId;
  title: string;
  status: TaskStatus;
  priority: Priority;
  status_reason: StatusReason | null;
  company_id: CompanyId;
  company_name: string;
  assignee_id: EmployeeId | null;
  assignee_name: string | null;
  updated_at: IsoDateTime;
  criteria: number;
  executing: boolean;
}

export interface ApprovalView {
  request: ApprovalRequest;
  employee_name: string | null;
  employee_title: string | null;
  task_title: string | null;
  company_name: string | null;
  policy: ApprovalPolicy | null;
  /** Set when the employee is retired or suspended: it can only be denied. */
  left?: "task_employee_retired" | "task_employee_suspended" | null;
}

export interface CompanyOverview {
  company: Company;
  stats: CompanyStats;
  task_stats: CompanyTaskStats;
  working: RunSummary[];
  waiting_runs: RunSummary[];
  pending_approvals: number;
  blocked_tasks: TaskBrief[];
  reviewing_tasks: TaskBrief[];
}

export interface CompanyBrief {
  id: CompanyId;
  name: string;
  headcount: number;
  open_tasks: number;
}

export interface Briefing {
  companies: CompanyBrief[];
  pending_approvals: ApprovalView[];
  reviewing_tasks: TaskBrief[];
  blocked_tasks: TaskBrief[];
  failed_tasks: TaskBrief[];
  waiting_runs: RunSummary[];
  working: RunSummary[];
  work_errors: WorkError[];
  /** What startup recovery found, or `null` if it has not run. */
  recovery: RecoveryReport | null;
}

export interface WorkCounts {
  working: number;
  pending_approvals: number;
  reviewing_tasks: number;
  blocked_tasks: number;
  waiting_runs: number;
}

export interface EmployeeRow {
  employee: Employee;
  department_name: string | null;
  manager_name: string | null;
  /** The employee's unfinished run, if any. */
  run: RunSummary | null;
  open_tasks: number;
}

export interface OrgView {
  chart: OrgChart;
  departments: Department[];
  employees: EmployeeRow[];
}

export interface EmployeeProfileView {
  employee: Employee;
  company_name: string;
  department: Department | null;
  chain_of_command: EmployeeSummary[];
  direct_reports: EmployeeSummary[];
  effective_tools: string[];
  /** When this employee asks the owner: the company's policy, or their own if stricter. */
  approval_policy: ApprovalPolicy;
  company_approval_policy: ApprovalPolicy;
  permissions: string[];
  /** Grants with no tool behind them in this build. */
  unbacked_tools: string[];
  workload: EmployeeWorkload | null;
  current_run: RunSummary | null;
  open_tasks: TaskBrief[];
  recent_runs: RunSummary[];
  handovers: HandoverReport[];
  recent_tool_calls: AuditRecord[];
}

export interface TaskView {
  detail: TaskDetail;
  company_name: string;
  assignee: EmployeeSummary | null;
  timeline: TimelineEntry[];
  runs: RunSummary[];
  tool_calls: AuditRecord[];
  approvals: ApprovalRequest[];
  executing: boolean;
  last_error: WorkError | null;
  /** aai-app `LeftAssignee`: its employee is retired or suspended, so the task does not start. */
  left_assignee?: "task_employee_retired" | "task_employee_suspended" | null;
}

export interface RunDetail {
  run: RunSummary;
  objective: string;
  notes: ProgressNotes;
  result: string | null;
  transcript: { role: Role; content: ContentPart[] }[];
  executions: ToolExecution[];
  handovers: HandoverReport[];
  tool_calls: AuditRecord[];
  /** The repository instruction files given to the run as untrusted notes (aai-workforce/src/project_notes). */
  project_notes: RunProjectNotes | null;
  /** Tokens, time and cost per step, as recorded (aai-app/src/run_trace.rs). */
  trace: RunTrace;
  /** Steps whose answer stopped at its output limit (aai-runtime RunState.cut_offs). */
  cut_offs: CutOff[];
  /** Knowledge Base documents the app gave the employee for this work. */
  sources: AnswerSources;
}

/** A step whose answer was cut off at its output limit. `output_tokens`: as the provider reported, `null` if it did not. */
export interface CutOff {
  step: number;
  output_tokens: number | null;
}

/** One model request a run step made, as the gateway recorded it. `null`: the provider did not report it. */
export interface RunStepUsage {
  step: number;
  at: IsoDateTime;
  account_id: AccountId;
  model_id: string;
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  cost_usd: number | null;
  latency_ms: number;
  success: boolean;
  error_kind: string | null;
}

/** One launch of an external CLI agent, as the CLI reported it. */
export interface CliLaunchUsage {
  at: IsoDateTime;
  agent_id: string;
  model_id: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  duration_ms: number;
  /** About this at the vendor's API list price; never what was billed. `null` without a model, tokens or price. */
  api_list_price_usd: number | null;
  /** Claude Code's own estimate (`total_cost_usd`); never what was billed. `null` when it gave none, and for other CLIs. */
  cli_estimate_usd: number | null;
  /** Tokens per model; empty when the CLI did not report them so. */
  models: CliModelTokens[];
}

/** `aai_extagent::ModelTokens`. */
export interface CliModelTokens {
  model: string;
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
}

export interface RunTrace {
  model_requests: RunStepUsage[];
  cli_launches: CliLaunchUsage[];
}

export type AgentFileKind = "agents_md" | "claude_md" | "gemini_md" | "copilot_instructions" | "cursor_rule" | "skill";

export interface AgentFileUse {
  path: string;
  kind: AgentFileKind;
  chars: number;
  truncated: boolean;
  listed_only: boolean;
}

export interface RunProjectNotes {
  run_id: RunId;
  checkout: string;
  files: AgentFileUse[];
  skills: { name: string; description: string; path: string }[];
  warnings: string[];
  truncated: boolean;
  updated_at: string;
}

// ---- notifications (aai-comms/src/notification/model.rs) -------------------

export type NotificationKind =
  | "task_completed"
  | "milestone_reached"
  | "agent_blocked"
  | "agent_failed"
  | "approval_needed"
  | "usage_limit_reached"
  | "agent_switched_provider"
  | "agent_resumed"
  | "department_behind"
  | "critical_issue"
  | "system_notice";

export interface AppNotification {
  id: Uuid;
  kind: NotificationKind | (string & {});
  severity: "info" | "success" | "warning" | "critical";
  title: string;
  body: string;
  entities: { task?: TaskId | null; project?: ProjectId | null; employee?: EmployeeId | null; company?: CompanyId | null; account?: AccountId | null };
  created_at: IsoDateTime;
  read_at: IsoDateTime | null;
  dismissed_at: IsoDateTime | null;
}

// ---- preferences and system (aai-app/src/preferences.rs; commands/system.rs)

export type Theme = "dark" | "light" | "system";
export const ACCENTS = ["orange", "clay", "cobalt", "teal", "green", "amber", "violet", "rose"] as const;
export type Accent = (typeof ACCENTS)[number];

export interface Preferences {
  theme: Theme;
  accent: Accent;
  /** Ids of pinned navigation areas, in display order. */
  pinned: string[];
  nav_collapsed: boolean;
  /** Every group on the rail instead of the simple five buttons. */
  show_all_features: boolean;
  /** Check for a signed release once at startup. null: never chosen (first-run setup). */
  auto_check_updates: boolean | null;
  /** The version whose "What's new" was last closed, or the one a new install started on. null: never stored. */
  last_seen_version: string | null;
}

export interface EmergencyStopState {
  engaged: boolean;
  /** False: the stop holds now but could not be saved yet, so a restart may lose it. The app keeps trying. */
  saved: boolean;
  /** Chat turns generating right now. */
  active_turns: number;
}

export interface SystemInfo {
  app_version: string;
  tauri_version: string;
  os: string;
  arch: string;
  data_dir: string;
  log_dir: string;
  database_path: string;
  database_size_bytes: number;
  credential_store: string;
  debug_build: boolean;
}

// ---- commands ---------------------------------------------------------------

/** Names of the Tauri events the backend emits (src-tauri/src/events.rs). */
export const BACKEND_EVENT = "aai://event";
export const BACKEND_EVENTS_LAGGED = "aai://events-lagged";
export const BACKEND_NOTIFICATION = "aai://notification";

export const api = {
  providerCatalog: () => call<ProviderDescriptor[]>("provider_catalog"),

  accountsList: () => call<ProviderAccount[]>("accounts_list"),
  accountAdd: (account: NewAccount) => call<ProviderAccount>("account_add", { account }),
  accountUpdate: (id: AccountId, patch: AccountPatch) => call<ProviderAccount>("account_update", { id, patch }),
  accountRemove: (id: AccountId) => call<null>("account_remove", { id }),
  accountResetHealth: (id: AccountId) => call<null>("account_reset_health", { id }),

  /** Lists the account's models and syncs the registry. Doubles as the connection test. */
  modelsDiscover: (accountId: AccountId) => call<DiscoveryReport>("models_discover", { accountId }),
  modelsList: (accountId?: AccountId) => call<ModelEntry[]>("models_list", { accountId: accountId ?? null }),
  modelAddManual: (accountId: AccountId, modelId: string) => call<null>("model_add_manual", { accountId, modelId }),
  modelSetOverrides: (accountId: AccountId, modelId: string, overrides: ModelOverrides) =>
    call<null>("model_set_overrides", { accountId, modelId, overrides }),

  localProbe: (provider: ProviderKind, baseUrl?: string) => call<LocalProbe>("local_probe", { provider, baseUrl: baseUrl ?? null }),
  localProbeAll: () => call<LocalProbe[]>("local_probe_all"),

  conversationsList: () => call<Conversation[]>("conversations_list"),
  conversationCreate: (conversation: NewConversation) => call<Conversation>("conversation_create", { conversation }),
  conversationGet: (id: ConversationId) => call<ConversationThread>("conversation_get", { id }),
  conversationRename: (id: ConversationId, title: string) => call<Conversation>("conversation_rename", { id, title }),
  conversationSetModel: (id: ConversationId, accountId: AccountId, modelId: string) =>
    call<Conversation>("conversation_set_model", { id, accountId, modelId }),
  conversationDelete: (id: ConversationId) => call<null>("conversation_delete", { id }),

  /**
   * Run one streamed turn. `onEvent` receives progress; the promise resolves
   * with the persisted assistant message once the turn has ended (completed,
   * failed at the provider, or stopped) and rejects only if it could not start.
   */
  chatSend: (request: TurnRequest, onEvent: (event: TurnEvent) => void) => {
    const channel = new Channel<TurnEvent>();
    channel.onmessage = onEvent;
    return call<ConversationMessage>("chat_send", { request, onEvent: channel });
  },
  chatCancel: (requestId: string) => call<boolean>("chat_cancel", { requestId }),

  usageSummary: (since: IsoDateTime, accountId?: AccountId) =>
    call<UsageSummary>("usage_summary", { since, accountId: accountId ?? null }),
  usageBreakdown: (since: IsoDateTime, by: UsageGroup) => call<UsageBreakdown[]>("usage_breakdown", { since, by }),
  usageTimeseries: (since: IsoDateTime, bucket: Bucket, utcOffsetMinutes: number) =>
    call<UsagePoint[]>("usage_timeseries", { since, bucket, utcOffsetMinutes }),

  activityList: (query: ActivityQuery) => call<ActivityPage>("activity_list", { query }),

  settingsGet: () => call<Preferences>("settings_get"),
  settingsSet: (preferences: Preferences) => call<Preferences>("settings_set", { preferences }),

  emergencyStopGet: () => call<EmergencyStopState>("emergency_stop_get"),
  emergencyStopSet: (engaged: boolean) => call<EmergencyStopState>("emergency_stop_set", { engaged }),

  systemInfo: () => call<SystemInfo>("system_info"),

  companyTemplates: () => call<TemplateSummary[]>("company_templates"),
  companyTemplate: (id: string) => call<CompanyTemplate>("company_template", { id }),
  companiesList: () => call<Company[]>("companies_list"),
  companyCreate: (company: NewCompany) => call<Company>("company_create", { company }),
  companyCreateFromTemplate: (templateId: string, options: TemplateOptions) =>
    call<InstantiatedCompany>("company_create_from_template", { templateId, options }),
  companyUpdate: (id: CompanyId, patch: CompanyPatch) => call<Company>("company_update", { id, patch }),
  companyOverview: (id: CompanyId) => call<CompanyOverview>("company_overview", { id }),
  orgView: (companyId: CompanyId, includeRetired: boolean) => call<OrgView>("org_view", { companyId, includeRetired }),
  departmentCreate: (department: NewDepartment) => call<Department>("department_create", { department }),
  employeeProfile: (id: EmployeeId) => call<EmployeeProfileView>("employee_profile", { id }),
  employeeHire: (employee: NewEmployee) => call<Employee>("employee_hire", { employee }),
  jobRulesUnclear: () => call<UnclearJobRule[]>("job_rules_unclear"),
  employeeUpdate: (id: EmployeeId, patch: EmployeePatch) => call<Employee>("employee_update", { id, patch }),
  employeeSetStatus: (id: EmployeeId, status: EmploymentStatus) => call<Employee>("employee_set_status", { id, status }),
  employeeReinstate: (id: EmployeeId) => call<Employee>("employee_reinstate", { id }),
  employeeRetire: (id: EmployeeId) => call<Employee>("employee_retire", { id }),
  employeeChangeManager: (id: EmployeeId, managerId: EmployeeId | null) => call<Employee>("employee_change_manager", { id, managerId }),
  employeeMoveDepartment: (id: EmployeeId, departmentId: DepartmentId | null) =>
    call<Employee>("employee_move_department", { id, departmentId }),

  tasksList: (filter: TaskFilter) => call<Task[]>("tasks_list", { filter }),
  taskBoard: (companyId: CompanyId) => call<Board>("task_board", { companyId, projectId: null }),
  taskGet: (id: TaskId) => call<TaskView>("task_get", { id }),
  taskCreate: (task: NewTask) => call<Task>("task_create", { task }),
  taskKindSuggest: (title: string, job: string | null) => call<KindSuggestion | null>("task_kind_suggest", { title, job }),
  taskUpdate: (id: TaskId, patch: TaskPatch) => call<Task>("task_update", { id, patch }),
  taskTransition: (id: TaskId, transition: Transition) => call<TransitionOutcome>("task_transition", { id, transition }),
  taskAssign: (id: TaskId, employeeId: EmployeeId | null) => call<Task>("task_assign", { id, employeeId }),
  taskAddDependency: (id: TaskId, dependsOn: TaskId) => call<Task>("task_add_dependency", { id, dependsOn }),
  taskRemoveDependency: (id: TaskId, dependsOn: TaskId) => call<Task>("task_remove_dependency", { id, dependsOn }),
  /** Move a card to a board column. `interrupt` confirms stopping an employee who is working on it. */
  taskMove: (id: TaskId, column: ColumnKey, interrupt: boolean) => call<MoveOutcome>("task_move", { id, column, interrupt }),
  assignmentProposals: (companyId: CompanyId, limit: number) => call<ProposedAssignment[]>("assignment_proposals", { companyId, limit }),

  workStart: (taskId: TaskId) => call<ActiveWork>("work_start", { taskId }),
  workAssignAndStart: (taskId: TaskId, employeeId: EmployeeId) => call<ActiveWork>("work_assign_and_start", { taskId, employeeId }),
  workStop: (runId: RunId) => call<null>("work_stop", { runId }),
  workRunning: () => call<ActiveWork[]>("work_running"),
  workOverlaps: (companyId: CompanyId) => call<OverlapNotice[]>("work_overlaps", { companyId }),
  workReviewWaits: (companyId: CompanyId) => call<ReviewWait[]>("work_review_waits", { companyId }),
  workStartHeld: (companyId: CompanyId) => call<{ started: number; still_held: number }>("work_start_held", { companyId }),
  workCounts: () => call<WorkCounts>("work_counts"),
  workResumeWaiting: () => call<ResumeAttempt[]>("work_resume_waiting"),
  workDismissError: (taskId: TaskId) => call<null>("work_dismiss_error", { taskId }),
  agentRuns: (companyId: CompanyId | null, recentFinished: number) => call<RunSummary[]>("agent_runs", { companyId, recentFinished }),
  runGet: (id: RunId) => call<RunDetail>("run_get", { id }),
  briefing: () => call<Briefing>("briefing"),

  approvalsPending: (companyId: CompanyId | null) => call<ApprovalView[]>("approvals_pending", { companyId }),
  approvalsDecided: (companyId: CompanyId | null, limit: number) => call<ApprovalView[]>("approvals_decided", { companyId, limit }),
  /** Owner decisions. Only this UI calls these; employees have no route to them. */
  approvalApprove: (id: ApprovalId, note: string | null) => call<ApprovalOutcome>("approval_approve", { id, note }),
  approvalReject: (id: ApprovalId, reason: string | null) => call<ApprovalOutcome>("approval_reject", { id, reason }),
  reviewsPending: (companyId: CompanyId | null) => call<TaskView[]>("reviews_pending", { companyId }),
  reviewComplete: (taskId: TaskId, verified: CriterionVerdict[]) => call<Task>("review_complete", { taskId, verified }),
  reviewSendBack: (taskId: TaskId, feedback: string, restart: boolean) => call<Task>("review_send_back", { taskId, feedback, restart }),

  notificationsList: (unreadOnly: boolean, limit: number) => call<AppNotification[]>("notifications_list", { unreadOnly, limit }),
  notificationsUnreadCount: () => call<number>("notifications_unread_count"),
  notificationMarkRead: (id: Uuid) => call<AppNotification>("notification_mark_read", { id }),
  notificationsMarkAllRead: () => call<number>("notifications_mark_all_read"),
} as const;

/** The command exists but its subsystem is not wired yet: show "not available yet", never stand-in data. */
export function isNotConnected(error: unknown): boolean {
  return error instanceof AppError && error.code === "not_connected";
}
