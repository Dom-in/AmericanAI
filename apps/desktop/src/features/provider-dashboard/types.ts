/**
 * Provider dashboard: providers, their accounts, per-account health, billing
 * facts, limits and models.
 *
 * Field names mirror the backend where it already has them:
 * - `ProviderDescriptor`, `Region` and `ProviderKind` in crates/aai-gateway/src/catalog.rs
 * - `ProviderAccount`, `AccountHealth`, `HealthStatus`, `AuthMethod` in crates/aai-gateway/src/accounts.rs
 * - `NewAccount`, `AccountPatch` and `DiscoveryReport` in crates/aai-gateway/src/gateway.rs
 * - `ModelOverrides.disabled` in crates/aai-gateway/src/types.rs
 * - `ProviderError::kind()` strings in crates/aai-gateway/src/error.rs
 * - `AuthConfig`, `Allowance`, `ConnectionStatus` and `Detection` in crates/aai-extagent/src/{auth,connect}.rs
 * - `ConnectionKind` in crates/aai-staffing/src/pool.rs
 *
 * Everything marked "NOT IN BACKEND YET" has no Rust counterpart on
 * 2026-12-18; the adapter must fill it (or return the documented "unknown"
 * value) until the backend grows it. Request types (`NewAccount`,
 * `AccountPatch`, `NewSubscription`) carry only fields the backend stores:
 * the gateway silently drops unknown fields, so nothing the owner types may
 * travel in a field it does not read. See README.md.
 */
import type { TestBilling } from "@/lib/api-connection";
import type { ObservedUsage } from "@/lib/ext-usage";

export type IsoDateTime = string;
/** A calendar date, `YYYY-MM-DD`. */
export type IsoDate = string;
export type AccountId = string;
/** `ProviderKind` in snake_case, e.g. "anthropic", "open_ai", "lm_studio". Kept open so new kinds need no UI change. */
export type ProviderKind = string;

// ---- Connection kinds -----------------------------------------------------------

/**
 * How one connection reaches a vendor (`aai_staffing::ConnectionKind`). One
 * vendor can have several connections of different kinds (for example a key
 * and a subscription sign-in).
 * - `api_key` and `local` are gateway accounts (`ProviderAccount`; `local`
 *   when the descriptor is local).
 * - `subscription` is NOT a gateway account: it is an `aai_extagent`
 *   `ExternalAgentSpec` with `auth.mode = "vendor_login"`, created through
 *   `addSubscription`.
 */
export type ConnectionKind =
  /** An API key from the vendor's developer console. */
  | "api_key"
  /** The owner's own subscription, through the vendor's official app or CLI (Claude Code, Antigravity, ...). */
  | "subscription"
  /** A model server on this computer or the local network. */
  | "local";

export const CONNECTION_KINDS: readonly ConnectionKind[] = ["api_key", "subscription", "local"];

/**
 * Whether the vendor's official app allows subscription use from AmericanAI.
 * From the extagent spec's `AuthConfig` (`vendor_login: Allowance`,
 * `terms_source`) and `ExternalAgentSpec.display_name`.
 */
export interface VendorLoginInfo {
  /** `ExternalAgentSpec.id` of the vendor's CLI, e.g. "claude-code". */
  agent_id: string;
  /** The vendor's own app or CLI that signs in, e.g. "Claude Code" or "Antigravity". */
  app_name: string;
  /** `AuthConfig.vendor_login.status == "allowed"`. False when the vendor's terms do not allow it; the option is then disabled. */
  allowed: boolean;
  /** `Allowance::NotAllowed.reason`, in plain words. */
  not_allowed_reason: string | null;
  /** `AuthConfig.terms_source`: a terms URL or a MUST_SUPPORT.md section. Free text, shown as text. */
  terms_source: string | null;
}

/**
 * `aai_extagent::ConnectionStatus.state`, except `cli_missing`, which the
 * adapter reports as `app_not_installed`, and `not_allowed_by_vendor_terms`,
 * reported as `not_allowed`. `key_set` / `key_not_set` only occur for a CLI
 * run with an API key.
 */
export type VendorLoginState = "signed_in" | "not_signed_in" | "app_not_installed" | "not_allowed" | "key_set" | "key_not_set" | "unknown";

/**
 * The sign-in state of a vendor app. There is no account label: AmericanAI
 * never reads the CLI's output or credential files, only its status
 * command's exit code.
 */
export interface VendorLoginStatus {
  state: VendorLoginState;
  /** Set by the adapter when it asked. */
  checked_at: IsoDateTime;
  /** `reason` of `not_allowed` / `unknown`, `looked_for` of `cli_missing`, or why the check failed. */
  message: string | null;
}

/** A vendor app or CLI that can carry a sign-in (`aai_extagent::Detection` plus its status). */
export interface ExternalAgent {
  /** `Detection.agent_id`: the spec id. */
  agent_id: string;
  /** NOT IN BACKEND YET: the spec has no provider; the adapter maps spec id -> kind ("claude-code" -> "anthropic", "antigravity" -> "gemini"). */
  provider: ProviderKind;
  app_name: string;
  installed: boolean;
  version: string | null;
  login: VendorLoginState;
  /** What the vendor's CLI last reported about the subscription's usage windows; null: not available. */
  usage: ObservedUsage | null;
}

// ---- Providers ---------------------------------------------------------------

/** How a provider is listed. NOT IN BACKEND YET: derive from `local` and the tracker's tables. */
export type ProviderGroup = "cloud" | "aggregator" | "local";

export const PROVIDER_GROUPS: readonly ProviderGroup[] = ["cloud", "aggregator", "local"];

/** Whether a setup field is shown, and whether it must be filled. */
export type FieldNeed = "hidden" | "optional" | "required";

/** `aai_gateway::Region`. Choosing one sets the account's `base_url`; the region itself is not stored. */
export interface RegionOption {
  /** e.g. "eu-central-1" or "intl". */
  id: string;
  label: string;
  base_url: string;
}

/** Which fields the "Add account" form shows for this provider. NOT IN BACKEND YET. */
export interface SetupFields {
  api_key: FieldNeed;
  /** Shown only where the provider needs it (self-hosted, per-resource or custom endpoints). */
  base_url: FieldNeed;
  /** Region or site picker, e.g. Bedrock regions or the international / China site. Empty means no picker. */
  regions: RegionOption[];
  /** "Region" or "Site", as the provider calls it. */
  region_label: string | null;
  /**
   * Azure: deployment names. NOT STORED YET: the gateway account has no
   * field for them, so the form only says to add each deployment as a model
   * after saving. Never sent in a request.
   */
  azure_deployments: FieldNeed;
  /**
   * Cloudflare Workers AI: the account id. Not a field of its own: it is put
   * into `ProviderInfo.base_url_template` (`{account_id}`) and saved as the
   * account's `base_url`.
   */
  cloudflare_account_id: FieldNeed;
  /** Where the user creates an API key, from the provider's documentation. */
  api_key_page_url: string | null;
}

/**
 * Whether the provider bills the connection test (aai-gateway `TestBilling`).
 * Never "free": a cloud call without tokens is "unknown".
 */
export type { TestBilling };

export type BillingClaimKind = "free_tier" | "trial_credit" | "paid_only" | "pay_as_you_go" | "local";

/**
 * One statement about free or paid use, exactly as the provider documents it.
 * NOT IN BACKEND YET: source is docs/integrations/providers/<name>.md.
 */
export interface BillingClaim {
  kind: BillingClaimKind;
  /** The provider's own terms in plain words, e.g. "50 requests a day on free models." */
  text: string;
  /** The provider says it is a promotion or may change or end. */
  may_end: boolean;
  source_url: string;
  /** When someone last checked the source. */
  checked_on: IsoDate;
}

/** `ProviderDescriptor` (aai-gateway catalog.rs) plus dashboard fields. */
export interface ProviderInfo {
  kind: ProviderKind;
  name: string;
  protocol: string;
  default_base_url: string | null;
  requires_api_key: boolean;
  /** Runs on the user's own hardware: no per-token charge. */
  local: boolean;
  /** Plain-language note from the descriptor. Subscription warnings are read from here. */
  notes: string;
  /** Shape of the URL when there is no default, e.g. `https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1`. */
  base_url_template: string | null;
  /** An adapter exists: accounts of this kind can be added. When false, "Add" is disabled. */
  adapter_ready: boolean;
  /** Plans or keys of this provider the app must not use; shown as a warning. */
  plans_not_to_use: string | null;
  // -- NOT IN BACKEND YET --
  group: ProviderGroup;
  status_page_url: string | null;
  setup: SetupFields;
  /** From `ConnectionTestPlan::for_provider`: local -> "not_billed", `key_test` "minimal_chat" -> "billed", else "unknown". */
  test_billing: TestBilling;
  /** The provider has an API that reports remaining credits or balance. */
  balance_api: boolean;
  billing: BillingClaim[];
  /** Kinds of connection the owner may add for this vendor ("local" for local runtimes). */
  connection_kinds: ConnectionKind[];
  /** Present when the vendor has an official app (an extagent spec) that signs in with a subscription. */
  vendor_login: VendorLoginInfo | null;
}

// ---- Accounts ------------------------------------------------------------------

/** aai-gateway accounts.rs `HealthStatus`. */
export type HealthStatus = "unknown" | "healthy" | "degraded" | "unavailable";
export type AuthMethod = "api_key" | "none" | "oauth";

/** aai-gateway accounts.rs `AccountHealth`. */
export interface AccountHealth {
  status: HealthStatus;
  last_success_at: IsoDateTime | null;
  last_error_at: IsoDateTime | null;
  /** `ProviderError::kind()`: "rate_limited", "quota_exhausted", "auth", "server", "network", ... */
  last_error_kind: string | null;
  last_error: string | null;
  consecutive_failures: number;
  /** The router does not use the account before this time. */
  unavailable_until: IsoDateTime | null;
}

/** One model on one account: `ModelEntry` (aai-app models.rs) of `models_list`. */
export interface AccountModel {
  model_id: string;
  display_name: string;
  /** In the account's latest listing. */
  available: boolean;
  /** `!ModelOverrides.disabled`. */
  enabled: boolean;
  /**
   * Per-model cap on tokens per request (output). `null` = the provider's own
   * limit. Stored in the model catalogue (`aai_models::OwnerSettings`), not
   * the gateway registry; the router does not enforce it yet.
   */
  max_tokens_per_request: number | null;
  /** `info.max_output_tokens`: the provider's own output limit, when the listing reports it. */
  provider_max_output_tokens: number | null;
}

/**
 * aai-gateway accounts.rs `ProviderAccount` plus fields the adapter derives.
 * The key itself never comes back. A `subscription` connection is shown
 * with the same shape, built by the adapter from the extagent spec
 * (`id` = spec id, `auth_method` "none", no base URL, cap or models).
 * Region and Cloudflare account id are not stored: `logic.ts` reads them
 * back from `base_url`.
 */
export interface ProviderAccount {
  id: AccountId;
  provider: ProviderKind;
  display_name: string;
  auth_method: AuthMethod;
  base_url: string | null;
  /** A key is stored for this account. */
  has_secret: boolean;
  account_group: string | null;
  /** Lower is preferred. */
  priority: number;
  enabled: boolean;
  /** The monthly spending cap, US dollars. `null` = no cap. */
  monthly_limit_usd: number | null;
  default_model: string | null;
  health: AccountHealth;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  // -- Derived by the adapter --
  /** `subscription` for extagent specs; `local` when the descriptor is local; otherwise `api_key`. */
  connection: ConnectionKind;
  /** `usage_summary { since: start of the UTC month, accountId }.known_cost_usd`; `null` when unknown. Requests with unknown cost are not in it. */
  month_spend_usd: number | null;
  /** From `models_list { accountId }`. */
  models: AccountModel[];
}

/**
 * aai-gateway gateway.rs `NewAccount`, exactly: an API-key or local
 * connection. A chosen region or a Cloudflare account id is already folded
 * into `base_url`.
 */
export interface NewAccount {
  provider: ProviderKind;
  display_name: string;
  base_url: string | null;
  /** Written to the OS credential store by the backend; never persisted, never returned. */
  api_key: string | null;
  account_group: string | null;
  priority: number | null;
  monthly_limit_usd: number | null;
}

/**
 * A subscription connection: the vendor's own app, signed in by the owner.
 * The adapter saves the vendor's extagent spec (`ext_agent_save`) with
 * `auth.mode = "vendor_login"`. No key, address or cap.
 */
export interface NewSubscription {
  provider: ProviderKind;
  /** `VendorLoginInfo.agent_id`. */
  agent_id: string;
  display_name: string;
}

/**
 * `AccountPatchInput` (src-tauri commands/accounts.rs), exactly. A missing
 * field means "unchanged"; `null` clears it. A subscription connection only
 * takes `display_name` and `enabled`.
 */
export interface AccountPatch {
  display_name?: string;
  base_url?: string | null;
  /** Only when the user typed a replacement key. */
  api_key?: string;
  account_group?: string | null;
  priority?: number;
  enabled?: boolean;
  monthly_limit_usd?: number | null;
  default_model?: string | null;
}

// ---- Reports ---------------------------------------------------------------------

/**
 * Result of a connection test. Backend: `models_discover` (`DiscoveryReport
 * { account_id, models_found }`). The adapter times the call for
 * `latency_ms`; on failure `failure_kind` is `ApiError.provider_kind` and
 * `message` is `ApiError.message`. The descriptor's `key_test` is not run by
 * any command yet.
 */
export interface ConnectionTestResult {
  ok: boolean;
  /** `ConnectionTestReport.billing`; `null` when the test failed before a report. */
  billing: TestBilling | null;
  /** `ConnectionTestReport.billing_note`: why `billing` has its value. */
  billing_note: string | null;
  /** A tiny chat request was sent (and recorded as usage). */
  sent_chat_request: boolean | null;
  models_found: number | null;
  latency_ms: number | null;
  /** `ProviderError::kind()` when it failed. */
  failure_kind: string | null;
  message: string | null;
}

/** Remaining credits. NOT IN BACKEND YET. */
export type BalanceReport =
  /** The provider has no API for it. */
  | { kind: "not_available" }
  | {
      kind: "balance";
      /** Amount left, in `currency`. */
      remaining: number;
      /** ISO 4217 code, or "credits" when the provider counts in its own units. */
      currency: string;
      fetched_at: IsoDateTime;
    };

export interface RateLimitWindow {
  /** e.g. "Requests per minute", "Tokens per day". */
  label: string;
  limit: number | null;
  remaining: number | null;
  resets_at: IsoDateTime | null;
}

/** Rate limits. NOT IN BACKEND YET (`rate_limit_headers_recorded` is always false today). */
export interface RateLimitReport {
  /** Where the numbers come from; "none" when the provider publishes nothing. */
  source: "response_headers" | "documentation" | "none";
  windows: RateLimitWindow[];
  observed_at: IsoDateTime | null;
  source_url: string | null;
}

export interface PriorityUpdate {
  account_id: AccountId;
  priority: number;
}

export interface ModelLimits {
  /** `null` removes the cap. */
  max_tokens_per_request: number | null;
}

/**
 * Everything the dashboard needs from the outside world, passed in as a prop
 * so the screen never calls Tauri itself. See README.md for wiring.
 */
export interface ProviderDashboardApi {
  /** `provider_catalog`. */
  listProviders(): Promise<ProviderInfo[]>;
  /** `accounts_list` joined with `models_list` and this month's spend. */
  listAccounts(): Promise<ProviderAccount[]>;
  /** `account_add`. API-key and local connections only. */
  addAccount(account: NewAccount): Promise<ProviderAccount>;
  /** `ext_agent_save` with the vendor's spec in `vendor_login` mode. */
  addSubscription(subscription: NewSubscription): Promise<ProviderAccount>;
  /** `account_update`, or for a subscription `ext_agent_save` (name) / `ext_agent_set_enabled`. */
  updateAccount(id: AccountId, patch: AccountPatch): Promise<ProviderAccount>;
  /** `account_remove` (also deletes the stored key), or `ext_agent_remove` for a subscription. */
  removeAccount(id: AccountId): Promise<void>;
  /** `models_discover` (or a 1-token request where the provider has no model listing). */
  testConnection(id: AccountId): Promise<ConnectionTestResult>;
  /** Several `account_update { priority }` calls, or one batch command. */
  setPriority(updates: PriorityUpdate[]): Promise<void>;
  /**
   * `model_set_overrides`, which replaces the whole overrides object: the
   * adapter must read the model's current `ModelEntry.overrides` and send it
   * back with only `disabled` changed.
   */
  setModelEnabled(accountId: AccountId, modelId: string, enabled: boolean): Promise<void>;
  /** `catalog_set_settings { key: { scope: { kind: "account", id, provider }, model_id }, patch: { max_tokens_per_request } }`. */
  setModelLimits(accountId: AccountId, modelId: string, limits: ModelLimits): Promise<void>;
  /** `account_update { monthly_limit_usd }`. */
  setSpendCap(accountId: AccountId, monthlyLimitUsd: number | null): Promise<void>;
  /** Only called when `ProviderInfo.balance_api` is true. */
  getBalance(accountId: AccountId): Promise<BalanceReport>;
  getRateLimits(accountId: AccountId): Promise<RateLimitReport>;
  /**
   * `ext_agent_open_login { agentId }`: opens the vendor CLI's own sign-in in
   * a visible window (which opens the vendor's website). Resolves as soon as
   * the window is open, not when the sign-in finishes; poll
   * `vendorLoginStatus` afterwards. AmericanAI never sees the password or
   * the login token.
   */
  startVendorLogin(agentId: string): Promise<void>;
  /** `ext_agent_status { agentId }`. */
  vendorLoginStatus(agentId: string): Promise<VendorLoginStatus>;
  /** `ext_agents_list`: vendor apps and CLIs and whether they are installed and signed in. */
  listExternalAgents(): Promise<ExternalAgent[]>;
}
