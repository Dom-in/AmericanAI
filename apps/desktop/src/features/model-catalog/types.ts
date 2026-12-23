/**
 * Model catalogue types. These mirror the serde JSON of `crates/aai-models`
 * (types.rs, query.rs, store/manual.rs, store/settings.rs, store/listing.rs,
 * store/sync.rs): snake_case fields and enum values, timestamps as RFC 3339
 * strings, ids as strings. Every difference from the Rust side belongs in the
 * adapter, not here.
 */

// ---- Enums ---------------------------------------------------------------------

/**
 * `aai_gateway::ProviderKind` as serde writes it (snake_case, with explicit
 * renames: `deepinfra`, `sambanova`, `siliconflow`, `minimax`, `litellm`,
 * `gpt4all` have no underscore). Kept open (`string`) so a kind added to the
 * gateway needs no UI change; `PROVIDER_KINDS` lists the kinds known today.
 */
export type ProviderKind = string;

/** `ProviderKind::ALL` (crates/aai-gateway/src/catalog.rs), in the same order. */
export const PROVIDER_KINDS: readonly ProviderKind[] = [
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
];

/** `aai_gateway::Support`: three-valued, never guessed as yes. */
export type Support = "yes" | "no" | "unknown";

/** `aai_models::Capability`. */
export type Capability = "streaming" | "tools" | "vision" | "structured_output" | "reasoning" | "embeddings" | "rerank" | "audio";

export const CAPABILITIES: readonly Capability[] = ["streaming", "tools", "vision", "structured_output", "reasoning", "embeddings", "rerank", "audio"];

/** `aai_models::Source`: where a value came from. */
export type Source = "provider_api" | "manual" | "inferred_from_name" | "local";

/** `aai_models::AccessTier`. `unknown` is the default and is never treated as free. */
export type AccessTier =
  | "local"
  | "free_unlimited_claimed"
  | "free_daily_limit"
  | "free_monthly_limit"
  | "free_trial"
  | "promo_credits"
  | "paid"
  | "unknown";

export const ACCESS_TIERS: readonly AccessTier[] = [
  "local",
  "free_unlimited_claimed",
  "free_daily_limit",
  "free_monthly_limit",
  "free_trial",
  "promo_credits",
  "paid",
  "unknown",
];

/** `aai_models::Origin`. */
export type Origin = "discovered" | "manual";

/** `aai_models::SortKey`. */
export type SortKey = "name" | "context" | "input_price" | "newest" | "priority";

export const SORT_KEYS: readonly SortKey[] = ["name", "context", "input_price", "newest", "priority"];

// ---- Keys --------------------------------------------------------------------------

/** `aai_models::Scope`, internally tagged by `kind`. */
export type Scope = { kind: "account"; id: string; provider: ProviderKind } | { kind: "provider"; provider: ProviderKind };

/** `aai_models::ModelKey`. */
export interface ModelKey {
  scope: Scope;
  model_id: string;
}

// ---- Entry -------------------------------------------------------------------------

export interface CapabilityValue {
  support: Support;
  source: Source;
}

/** `CapabilitySet` serializes as a map. A missing capability is unknown. */
export type CapabilitySet = Partial<Record<Capability, CapabilityValue>>;

/** Price per million tokens. `null` on the entry means unknown, never zero. */
export interface PriceInfo {
  input_per_mtok: number;
  output_per_mtok: number;
  cached_input_per_mtok: number | null;
  /** ISO 4217 code, for example "USD". */
  currency: string;
  source: Source;
  source_url: string | null;
  as_of: string;
}

export interface TierInfo {
  tier: AccessTier;
  /** The limit in the provider's words, for example "50 requests per day". */
  limit_text: string | null;
  /** `null` while the tier is unknown. */
  source: Source | null;
  source_url: string | null;
  as_of: string | null;
}

/** The owner's settings for one model. Stored by the catalogue, enforced by the router. */
export interface OwnerSettings {
  enabled: boolean;
  favourite: boolean;
  max_tokens_per_request: number | null;
  /** `null`: every company may use the model. */
  allowed_companies: string[] | null;
  /** Lower is preferred, within the account. */
  priority: number;
}

export const DEFAULT_PRIORITY = 100;
/** `aai_models::store::settings::PRIORITY_RANGE`. */
export const PRIORITY_MIN = -1_000_000;
export const PRIORITY_MAX = 1_000_000;
/** `aai_models::codec::MAX_MODEL_ID` (bytes). */
export const MAX_MODEL_ID = 512;
/** `aai_models::query::MAX_SEARCH_TEXT` (bytes). */
export const MAX_SEARCH_TEXT = 200;
/** `aai_models::query::MAX_LIMIT`. */
export const MAX_PAGE_SIZE = 200;

export interface CatalogEntry {
  id: number;
  provider: ProviderKind;
  account_id: string | null;
  model_id: string;
  family: string;
  display_name: string;
  context_window: number | null;
  max_output_tokens: number | null;
  local: boolean;
  origin: Origin;
  /** Name, context window and max output were set by the owner. */
  details_manual: boolean;
  capabilities: CapabilitySet;
  pricing: PriceInfo | null;
  access: TierInfo;
  settings: OwnerSettings;
  /** In the latest successful listing (manual entries are always available). */
  available: boolean;
  unavailable_since: string | null;
  first_seen_at: string;
  last_seen_at: string | null;
  updated_at: string;
}

// ---- Query -------------------------------------------------------------------------

/** `aai_models::ModelQuery`. Absent fields are not filtered on. */
export interface ModelQuery {
  text?: string;
  provider?: ProviderKind;
  account?: string;
  family?: string;
  /** Every listed capability must be a known "yes". */
  capabilities?: Capability[];
  tier?: AccessTier;
  local?: boolean;
  enabled?: boolean;
  favourite?: boolean;
  available?: boolean;
  /** First seen at or after this time. */
  new_since?: string;
  sort?: SortKey;
  /** 1 to 200; the backend clamps. */
  limit?: number;
  offset?: number;
}

export interface ModelPage {
  items: CatalogEntry[];
  /** Matches across all pages. */
  total: number;
  limit: number;
  offset: number;
  has_more: boolean;
}

// ---- Changes -----------------------------------------------------------------------

/** `aai_models::ManualModel`. Capabilities are `[capability, support]` pairs. */
export interface ManualModel {
  model_id: string;
  display_name: string | null;
  context_window: number | null;
  max_output_tokens: number | null;
  capabilities: [Capability, Support][];
}

/**
 * `aai_models::ManualPatch`. Absent leaves a field alone; `null` clears it
 * (the Rust fields use the `tristate` deserializer, so JSON `null` arrives as
 * "clear"). `display_name` cannot be cleared.
 */
export interface ManualPatch {
  display_name?: string;
  context_window?: number | null;
  max_output_tokens?: number | null;
  capabilities?: [Capability, Support][];
}

/**
 * The limit fields of `aai_models::SettingsPatch`. Absent leaves a field
 * alone; `null` clears it (`tristate` deserializer, as for `ManualPatch`).
 */
export interface LimitsPatch {
  max_tokens_per_request?: number | null;
  allowed_companies?: string[] | null;
  priority?: number;
}

// ---- Listing and refresh -------------------------------------------------------------

/** `aai_models::ListingStatus`. */
export interface ListingStatus {
  last_attempt_at: string;
  last_success_at: string | null;
  last_failure_at: string | null;
  last_error: string | null;
  consecutive_failures: number;
  last_count: number | null;
}

/** `aai_models::ScopeListingStatus`. Only scopes with a recorded attempt are returned. */
export interface ScopeListingStatus {
  scope: Scope;
  status: ListingStatus;
}

export interface SkippedModel {
  model_id: string;
  reason: string;
}

/** `aai_models::SyncReport`. */
export interface SyncReport {
  scope: Scope;
  listed: number;
  added: string[];
  refreshed: number;
  returned: string[];
  marked_unavailable: string[];
  skipped: SkippedModel[];
  rejected_prices: string[];
}

/** `aai_models::SyncOutcome`, internally tagged by `outcome`. */
export type SyncOutcome = ({ outcome: "applied" } & SyncReport) | { outcome: "listing_failed"; error: string };

/**
 * What a refresh returns: one outcome per account or provider scope that was
 * listed. `catalog_refresh` (aai-app catalog.rs `RefreshResult`).
 */
export interface RefreshResult {
  outcomes: { scope: Scope; outcome: SyncOutcome }[];
}

// ---- Names for the screen (optional adapter calls) ------------------------------------

export interface AccountOption {
  id: string;
  provider: ProviderKind;
  name: string;
}

export interface CompanyOption {
  id: string;
  name: string;
}

// ---- Adapter -----------------------------------------------------------------------

/**
 * Everything the catalogue screen needs from the outside world. Passed in as
 * a prop so the screen has no knowledge of Tauri commands; see README.md.
 * Calls that change a model return the updated entry.
 */
export interface ModelCatalogApi {
  search(query: ModelQuery): Promise<ModelPage>;
  setFavourite(key: ModelKey, favourite: boolean): Promise<CatalogEntry>;
  setEnabled(key: ModelKey, enabled: boolean): Promise<CatalogEntry>;
  setLimits(key: ModelKey, patch: LimitsPatch): Promise<CatalogEntry>;
  addManualModel(scope: Scope, model: ManualModel): Promise<CatalogEntry>;
  editManualModel(key: ModelKey, patch: ManualPatch): Promise<CatalogEntry>;
  /** Refused by the backend for discovered models; the screen only offers it for manual ones. */
  removeManualModel(key: ModelKey): Promise<void>;
  /** Lists every enabled account again and syncs the catalogue. */
  refresh(): Promise<RefreshResult>;
  /** Listing status of every scope (`CatalogStore::listing_statuses`), for "last synced" and failed listings. */
  listingStatus(): Promise<ScopeListingStatus[]>;
  /** Optional: account names, and accounts offered in "Add model manually". */
  listAccounts?(): Promise<AccountOption[]>;
  /** Optional: companies, for "only these companies may use it". */
  listCompanies?(): Promise<CompanyOption[]>;
}
