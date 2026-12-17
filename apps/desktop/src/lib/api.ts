/**
 * Typed bridge to the Rust backend.
 *
 * Every type here mirrors a serialised Rust type exactly (field names are the
 * Rust field names; enums are serde `snake_case`). The Rust source of each type
 * is named beside it. Nothing else in the app calls `invoke` directly.
 */
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";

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
  | "internal";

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
  | "internal";

interface ApiErrorPayload {
  code: ErrorCode;
  message: string;
  provider_kind: FailureKind | null;
  retry_after_secs: number | null;
}

export class AppError extends Error {
  readonly code: ErrorCode;
  readonly providerKind: FailureKind | null;
  readonly retryAfterSecs: number | null;

  constructor(payload: ApiErrorPayload) {
    super(payload.message);
    this.name = "AppError";
    this.code = payload.code;
    this.providerKind = payload.provider_kind;
    this.retryAfterSecs = payload.retry_after_secs;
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
    });
  }
  // Tauri itself rejected the call (bad arguments, missing permission, no backend).
  const message = typeof value === "string" ? value : value instanceof Error ? value.message : "Unknown error";
  return new AppError({ code: "internal", message, provider_kind: null, retry_after_secs: null });
}

/** True when running inside the desktop shell (false in a plain browser tab). */
export const hasBackend = (): boolean => isTauri();

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw toAppError(e);
  }
}

// ---- provider catalogue (aai-gateway/src/catalog.rs) -----------------------

export type ProviderKind =
  | "anthropic"
  | "open_ai"
  | "gemini"
  | "xai"
  | "deep_seek"
  | "mistral"
  | "open_router"
  | "together"
  | "fireworks"
  | "groq"
  | "perplexity"
  | "cohere"
  | "hugging_face"
  | "ollama"
  | "lm_studio"
  | "llama_cpp"
  | "local_ai"
  | "vllm"
  | "custom"
  | "mock";

export type Protocol = "open_ai_chat" | "anthropic_messages" | "ollama" | "mock";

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

export type AuthMethod = "api_key" | "none";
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
  "manager_reassigned",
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
}

export interface ActivityPage {
  events: AppEvent[];
  next: ActivityCursor | null;
}

// ---- preferences and system (aai-app/src/preferences.rs; commands/system.rs)

export type Theme = "dark" | "light" | "system";
export const ACCENTS = ["cobalt", "teal", "green", "amber", "violet", "rose"] as const;
export type Accent = (typeof ACCENTS)[number];

export interface Preferences {
  theme: Theme;
  accent: Accent;
  /** Ids of pinned navigation areas, in display order. */
  pinned: string[];
  nav_collapsed: boolean;
}

export interface EmergencyStopState {
  engaged: boolean;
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
} as const;
