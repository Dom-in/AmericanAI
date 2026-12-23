/**
 * Pure logic for the model catalogue: filter state and the query it becomes,
 * labels, formatting and badge rules, form validation. No React, no I/O.
 *
 * Honesty rules (see crates/aai-models/WIRING.md):
 * - a missing price is "Unknown", never "Free" or "$0";
 * - an unknown tier is "Access unknown", never free;
 * - "Free" only appears when the provider states it (a provider-reported tier,
 *   or one entered with the provider's page as its source);
 * - a capability guessed from the model's name is marked "inferred from name".
 */
import type {
  AccessTier,
  CatalogEntry,
  Capability,
  CapabilityValue,
  LimitsPatch,
  ManualModel,
  ManualPatch,
  ModelKey,
  ModelQuery,
  PriceInfo,
  ProviderKind,
  ScopeListingStatus,
  SortKey,
  Source,
  Support,
  TierInfo,
} from "./types";
import { formatMoney as formatCurrency, formatNumber, localizeFields, plural, t } from "@/lib/i18n";
import { MAX_MODEL_ID, MAX_SEARCH_TEXT, PRIORITY_MAX, PRIORITY_MIN } from "./types";

export const PAGE_SIZE = 50;
export const NEW_DAYS = 7;
const DAY_MS = 24 * 60 * 60 * 1000;

// ---- Labels ---------------------------------------------------------------------------

/** Names from each kind's `ProviderDescriptor.name` (crates/aai-gateway/src/catalog/*.rs). */
export const PROVIDER_LABEL: Readonly<Record<ProviderKind, string>> = {
  anthropic: "Anthropic",
  open_ai: "OpenAI",
  chat_gpt_plan: "ChatGPT plan",
  gemini: "Google Gemini",
  xai: "xAI (Grok)",
  deep_seek: "DeepSeek",
  mistral: "Mistral",
  open_router: "OpenRouter",
  together: "Together AI",
  fireworks: "Fireworks AI",
  groq: "Groq",
  perplexity: "Perplexity",
  cohere: "Cohere",
  hugging_face: "Hugging Face",
  ollama: "Ollama",
  lm_studio: "LM Studio",
  llama_cpp: "llama.cpp",
  local_ai: "LocalAI",
  vllm: "vLLM",
  custom: "Your own address",
  mock: "Practice mode (no AI)",
  azure_foundry: "Azure AI Foundry / Azure OpenAI",
  ai21: "AI21 Labs",
  bedrock: "Amazon Bedrock",
  watsonx: "IBM watsonx.ai",
  nvidia_nim: "NVIDIA NIM (hosted)",
  nvidia_nim_self_hosted: "NVIDIA NIM (self-hosted)",
  cerebras: "Cerebras",
  deepinfra: "DeepInfra",
  novita: "Novita AI",
  sambanova: "SambaNova Cloud",
  hyperbolic: "Hyperbolic",
  siliconflow: "SiliconFlow",
  baidu_qianfan: "Baidu Qianfan",
  alibaba_model_studio: "Alibaba Cloud Model Studio",
  tencent_hunyuan: "Tencent Hunyuan (TokenHub)",
  zai: "Z.ai / Zhipu GLM",
  moonshot: "Moonshot AI (Kimi)",
  minimax: "MiniMax",
  aiml_api: "AI/ML API",
  vercel_ai_gateway: "Vercel AI Gateway",
  litellm: "LiteLLM proxy",
  cloudflare_workers_ai: "Cloudflare Workers AI",
  baseten: "Baseten Model APIs",
  jan: "Jan",
  gpt4all: "GPT4All",
  meta_model_api: "Meta Model API",
  nebius: "Nebius Token Factory",
  scaleway: "Scaleway Generative APIs",
  ovhcloud: "OVHcloud AI Endpoints",
  ionos: "IONOS AI Model Hub",
  upstage: "Upstage (Solar)",
  reka: "Reka",
  featherless: "Featherless",
  chutes: "Chutes",
  friendli: "FriendliAI",
  nscale: "Nscale",
  venice: "Venice.ai",
  requesty: "Requesty",
  stepfun: "StepFun",
  pollinations: "Pollinations",
  parasail: "Parasail",
  inference_net: "Inference.net",
  nano_gpt: "NanoGPT",
  gmi_cloud: "GMI Cloud",
  volcengine_ark: "Volcengine Ark / BytePlus ModelArk",
  llamafile: "llamafile",
  koboldcpp: "KoboldCpp",
  text_generation_webui: "text-generation-webui",
  docker_model_runner: "Docker Model Runner",
  lemonade: "Lemonade Server",
  foundry_local: "Foundry Local",
  paired_device: "Another PC of yours",
};
localizeFields(PROVIDER_LABEL as Record<string, string>, "modelCatalog.provider", ["custom", "mock", "paired_device"]);

/** The provider's name; a kind the UI does not know yet is shown from its id ("new_kind" -> "New kind"). */
export function providerLabel(kind: ProviderKind): string {
  const known = PROVIDER_LABEL[kind];
  if (known) return known;
  const words = kind.replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : t("modelCatalog.unknownProvider");
}

export const CAPABILITY_LABEL: Record<Capability, string> = {
  streaming: "Streaming",
  tools: "Tools",
  vision: "Vision",
  structured_output: "Structured output",
  reasoning: "Reasoning",
  embeddings: "Embeddings",
  rerank: "Rerank",
  audio: "Audio",
};
localizeFields(CAPABILITY_LABEL, "modelCatalog.capability", ["streaming", "tools", "vision", "structured_output", "reasoning", "embeddings", "rerank", "audio"]);

/** Capabilities offered as filters (audio is shown on rows but not filtered on). */
export const FILTER_CAPABILITIES: readonly Capability[] = ["vision", "tools", "structured_output", "reasoning", "streaming", "embeddings", "rerank"];

export const SORT_LABEL: Record<SortKey, string> = {
  name: "Name",
  context: "Context size",
  input_price: "Input price",
  newest: "Newest",
  priority: "Priority",
};
localizeFields(SORT_LABEL, "modelCatalog.sort", ["name", "context", "input_price", "newest", "priority"]);

/** Neutral tier names for the filter list (no "Free" claim is made by a filter). */
export const TIER_FILTER_LABEL: Record<AccessTier, string> = {
  local: "Local",
  free_unlimited_claimed: "Free, no stated limit",
  free_daily_limit: "Free with a daily limit",
  free_monthly_limit: "Free with a monthly limit",
  free_trial: "Free trial",
  promo_credits: "Promotional credits",
  paid: "Paid",
  unknown: "Unknown",
};
localizeFields(TIER_FILTER_LABEL, "modelCatalog.tierFilter", ["local", "free_unlimited_claimed", "free_daily_limit", "free_monthly_limit", "free_trial", "promo_credits", "paid", "unknown"]);

export const SOURCE_LABEL: Record<Source, string> = {
  provider_api: "from the AI service",
  manual: "set by you",
  inferred_from_name: "inferred from name",
  local: "runs on this computer",
};
localizeFields(SOURCE_LABEL, "modelCatalog.source", ["provider_api", "manual", "inferred_from_name", "local"]);

export const SUPPORT_LABEL: Record<Support, string> = { yes: "Yes", no: "No", unknown: "Unknown" };
localizeFields(SUPPORT_LABEL, "modelCatalog.support", ["yes", "no", "unknown"]);

// ---- Filter state ------------------------------------------------------------------------

export interface CatalogFilters {
  text: string;
  provider: ProviderKind | "";
  family: string;
  capabilities: Capability[];
  tier: AccessTier | "";
  localOnly: boolean;
  availableOnly: boolean;
  favouritesOnly: boolean;
  enabledOnly: boolean;
  newOnly: boolean;
  sort: SortKey;
  /** Zero-based page index. */
  page: number;
}

export const DEFAULT_FILTERS: CatalogFilters = {
  text: "",
  provider: "",
  family: "",
  capabilities: [],
  tier: "",
  localOnly: false,
  availableOnly: false,
  favouritesOnly: false,
  enabledOnly: false,
  newOnly: false,
  sort: "name",
  page: 0,
};

/** Apply a change. Any change other than the page itself goes back to the first page. */
export function patchFilters(f: CatalogFilters, patch: Partial<CatalogFilters>): CatalogFilters {
  const next = { ...f, ...patch };
  if (!("page" in patch)) next.page = 0;
  return next;
}

export function toggleCapability(f: CatalogFilters, c: Capability): CatalogFilters {
  const has = f.capabilities.includes(c);
  return patchFilters(f, { capabilities: has ? f.capabilities.filter((x) => x !== c) : [...f.capabilities, c] });
}

/** Filters that narrow the list (sort and page are not filters). */
export function activeFilterCount(f: CatalogFilters): number {
  return (
    (f.text.trim() ? 1 : 0) +
    (f.provider ? 1 : 0) +
    (f.family.trim() ? 1 : 0) +
    f.capabilities.length +
    (f.tier ? 1 : 0) +
    [f.localOnly, f.availableOnly, f.favouritesOnly, f.enabledOnly, f.newOnly].filter(Boolean).length
  );
}

export function clearFilters(f: CatalogFilters): CatalogFilters {
  return { ...DEFAULT_FILTERS, sort: f.sort };
}

/** Clip to at most `max` UTF-8 bytes at a character boundary. */
export function clipBytes(s: string, max: number): string {
  const enc = new TextEncoder();
  if (enc.encode(s).length <= max) return s;
  let out = "";
  let used = 0;
  for (const ch of s) {
    const n = enc.encode(ch).length;
    if (used + n > max) break;
    out += ch;
    used += n;
  }
  return out;
}

/**
 * The backend query for these filters. "Only" toggles that are off are left
 * out (not sent as `false`), so they do not filter.
 */
export function toQuery(f: CatalogFilters, now: Date, pageSize = PAGE_SIZE): ModelQuery {
  const q: ModelQuery = { sort: f.sort, limit: pageSize, offset: Math.max(0, f.page) * pageSize };
  const text = clipBytes(f.text.trim(), MAX_SEARCH_TEXT);
  if (text) q.text = text;
  if (f.provider) q.provider = f.provider;
  const family = f.family.trim();
  if (family) q.family = family;
  if (f.capabilities.length > 0) q.capabilities = [...new Set(f.capabilities)];
  if (f.tier) q.tier = f.tier;
  if (f.localOnly) q.local = true;
  if (f.availableOnly) q.available = true;
  if (f.favouritesOnly) q.favourite = true;
  if (f.enabledOnly) q.enabled = true;
  if (f.newOnly) q.new_since = new Date(now.getTime() - NEW_DAYS * DAY_MS).toISOString();
  return q;
}

/** A stable string for a query (for effect dependencies). `new_since` is rounded to the minute. */
export function queryKey(q: ModelQuery): string {
  const ns = q.new_since ? q.new_since.slice(0, 16) : undefined;
  return JSON.stringify({ ...q, new_since: ns });
}

export interface PageInfo {
  /** "1–50 of 230", or "No models". */
  label: string;
  canPrev: boolean;
  canNext: boolean;
}

export function pageInfo(page: { total: number; offset: number; items: unknown[]; has_more: boolean }): PageInfo {
  if (page.total === 0 || page.items.length === 0) return { label: page.total === 0 ? t("modelCatalog.noModels") : t("modelCatalog.zeroOf", { total: page.total }), canPrev: page.offset > 0, canNext: false };
  const from = page.offset + 1;
  const to = page.offset + page.items.length;
  return { label: t("modelCatalog.range", { from, to, total: page.total }), canPrev: page.offset > 0, canNext: page.has_more };
}

/**
 * The polite live text above the list. With filters on, an empty result says so in words,
 * because the empty state that appears below it is not a live region.
 */
export function resultsLiveText(info: PageInfo, total: number, filtered: boolean): string {
  if (total === 0 && filtered) return t("modelCatalog.noMatch");
  return info.label;
}

// ---- Keys ---------------------------------------------------------------------------------

export function entryKey(e: CatalogEntry): ModelKey {
  return {
    scope: e.account_id ? { kind: "account", id: e.account_id, provider: e.provider } : { kind: "provider", provider: e.provider },
    model_id: e.model_id,
  };
}

/** A string id for React keys and busy tracking. */
export function entryId(e: CatalogEntry): string {
  return `${e.provider}/${e.account_id ?? "*"}/${e.model_id}`;
}

export function replaceEntry(items: CatalogEntry[], updated: CatalogEntry): CatalogEntry[] {
  const id = entryId(updated);
  return items.map((e) => (entryId(e) === id ? updated : e));
}

// ---- Formatting -------------------------------------------------------------------------------

/** 200000 -> "200K", 1048576 -> "1.05M", null -> "Unknown". */
export function formatTokens(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n) || n <= 0) return t("modelCatalog.unknown");
  if (n < 1000) return formatNumber(Math.round(n));
  return formatNumber(n, { notation: "compact", maximumFractionDigits: n < 1_000_000 ? 1 : 2 });
}

/** "2026-12-18" style date, in UTC so tests and screens agree. `null` for missing or invalid. */
export function formatDate(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  return d.toISOString().slice(0, 10);
}

export function relativeTime(iso: string | null | undefined, now: Date): string | null {
  if (!iso) return null;
  const ms = new Date(iso).getTime();
  if (Number.isNaN(ms)) return null;
  const s = Math.round((now.getTime() - ms) / 1000);
  if (s < 45) return t("modelCatalog.justNow");
  const m = Math.round(s / 60);
  if (m < 60) return plural("modelCatalog.minutesAgo", m);
  const h = Math.round(m / 60);
  if (h < 24) return plural("modelCatalog.hoursAgo", h);
  const d = Math.round(h / 24);
  if (d < 30) return plural("modelCatalog.daysAgo", d);
  return t("modelCatalog.onDate", { date: formatDate(iso) ?? "" });
}

/** An amount in its own currency: "$3.00" for USD, "3.00 EUR" otherwise. Small prices keep their digits. */
export function formatMoney(amount: number, currency: string): string {
  const code = currency.trim().toUpperCase() || "USD";
  const digits = amount !== 0 && Math.abs(amount) < 0.01 ? 4 : 2;
  const options = { minimumFractionDigits: digits, maximumFractionDigits: digits };
  return code === "USD" ? formatCurrency(amount, "USD", options) : `${formatNumber(amount, options)} ${code}`;
}

// ---- Badge rules ------------------------------------------------------------------------------

export interface PriceView {
  known: boolean;
  /** "$3.00 in · $15.00 out", or "Unknown". */
  text: string;
  /** "per million tokens", or a reason the price is unknown. */
  unit: string;
  cached: string | null;
  /** Set when the price is not in US dollars. */
  currencyNote: string | null;
  /** "from the AI service", "set by you" ... */
  source: string | null;
  sourceUrl: string | null;
  /** "checked 2026-12-01". */
  checked: string | null;
}

export function priceView(pricing: PriceInfo | null): PriceView {
  if (!pricing || !Number.isFinite(pricing.input_per_mtok) || !Number.isFinite(pricing.output_per_mtok)) {
    return { known: false, text: t("modelCatalog.unknown"), unit: t("modelCatalog.noPrice"), cached: null, currencyNote: null, source: null, sourceUrl: null, checked: null };
  }
  const cur = pricing.currency.trim().toUpperCase() || "USD";
  const checked = formatDate(pricing.as_of);
  return {
    known: true,
    text: t("modelCatalog.priceText", { input: formatMoney(pricing.input_per_mtok, cur), output: formatMoney(pricing.output_per_mtok, cur) }),
    unit: t("modelCatalog.perMillion"),
    cached: pricing.cached_input_per_mtok != null && Number.isFinite(pricing.cached_input_per_mtok) ? t("modelCatalog.cachedInput", { price: formatMoney(pricing.cached_input_per_mtok, cur) }) : null,
    currencyNote: cur === "USD" ? null : t("modelCatalog.currencyNote", { currency: cur }),
    source: pricing.source === "local" ? t("modelCatalog.localNoCharge") : SOURCE_LABEL[pricing.source],
    sourceUrl: safeUrl(pricing.source_url),
    checked: checked ? t("modelCatalog.checked", { date: checked }) : null,
  };
}

/** Only http(s) links are shown as links. */
export function safeUrl(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:" ? u.toString() : null;
  } catch {
    return null;
  }
}

export function isFreeClaim(tier: AccessTier): boolean {
  return tier === "free_unlimited_claimed" || tier === "free_daily_limit" || tier === "free_monthly_limit" || tier === "free_trial" || tier === "promo_credits";
}

/** The provider itself states the free use: it reported the tier, or the owner entered it with the provider's page as source. */
export function freeIsStated(access: TierInfo): boolean {
  if (!isFreeClaim(access.tier)) return false;
  if (access.source === "provider_api") return true;
  return access.source === "manual" && safeUrl(access.source_url) != null;
}

export type BadgeTone = "neutral" | "ok" | "warn" | "danger" | "accent";

export interface TierView {
  label: string;
  tone: BadgeTone;
  /** The limit in the provider's words. */
  limit: string | null;
  /** "promotion, can end" for credits and trials. */
  caveat: string | null;
  source: string | null;
  sourceUrl: string | null;
  checked: string | null;
  /** A free tier without the provider's statement. */
  unverified: boolean;
}

export function tierView(access: TierInfo): TierView {
  const stated = freeIsStated(access);
  const base = {
    limit: access.limit_text?.trim() || null,
    source: access.source ? SOURCE_LABEL[access.source] : null,
    sourceUrl: safeUrl(access.source_url),
    checked: formatDate(access.as_of) ? t("modelCatalog.checked", { date: formatDate(access.as_of) ?? "" }) : null,
    unverified: isFreeClaim(access.tier) && !stated,
  };
  switch (access.tier) {
    case "local":
      return { ...base, label: t("modelCatalog.tierLocal"), tone: "accent", caveat: null };
    case "paid":
      return { ...base, label: t("modelCatalog.tierPaid"), tone: "neutral", caveat: null };
    case "unknown":
      return { ...base, label: t("modelCatalog.tierUnknown"), tone: "neutral", caveat: null };
    case "free_unlimited_claimed":
      return stated
        ? { ...base, label: t("modelCatalog.tierUnlimitedStated"), tone: "ok", caveat: null }
        : { ...base, label: t("modelCatalog.tierUnlimitedClaim"), tone: "warn", caveat: null };
    case "free_daily_limit":
      return stated ? { ...base, label: t("modelCatalog.tierDailyStated"), tone: "ok", caveat: null } : { ...base, label: t("modelCatalog.tierDailyClaim"), tone: "warn", caveat: null };
    case "free_monthly_limit":
      return stated ? { ...base, label: t("modelCatalog.tierMonthlyStated"), tone: "ok", caveat: null } : { ...base, label: t("modelCatalog.tierMonthlyClaim"), tone: "warn", caveat: null };
    case "free_trial":
      return { ...base, label: stated ? t("modelCatalog.tierTrialStated") : t("modelCatalog.tierTrialClaim"), tone: stated ? "ok" : "warn", caveat: t("modelCatalog.caveatTrial") };
    case "promo_credits":
      return { ...base, label: t("modelCatalog.tierPromo"), tone: stated ? "ok" : "warn", caveat: t("modelCatalog.caveatPromo") };
  }
}

export function isNew(e: CatalogEntry, now: Date): boolean {
  const t = new Date(e.first_seen_at).getTime();
  if (Number.isNaN(t)) return false;
  return now.getTime() - t <= NEW_DAYS * DAY_MS;
}

/** "Unavailable since 2026-12-01", "Unavailable", or null when available. */
export function unavailableLabel(e: CatalogEntry): string | null {
  if (e.available) return null;
  const d = formatDate(e.unavailable_since);
  return d ? t("modelCatalog.unavailableSince", { date: d }) : t("modelCatalog.unavailable");
}

export interface CapabilityChip {
  capability: Capability;
  label: string;
  support: Support;
  /** "Yes", "No", "Unknown". */
  value: string;
  inferred: boolean;
  /** "inferred from name", "set by you" ..., null when unknown. */
  note: string | null;
}

export function capabilityChips(e: CatalogEntry, order: readonly Capability[]): CapabilityChip[] {
  return order.map((c) => {
    const v: CapabilityValue = e.capabilities[c] ?? { support: "unknown", source: "provider_api" };
    const inferred = v.source === "inferred_from_name";
    return {
      capability: c,
      label: CAPABILITY_LABEL[c],
      support: v.support,
      value: SUPPORT_LABEL[v.support],
      inferred,
      note: v.support === "unknown" ? null : v.source === "provider_api" ? null : SOURCE_LABEL[v.source],
    };
  });
}

// ---- Listing status ---------------------------------------------------------------------------

/** The latest successful listing over every scope. */
export function lastSynced(statuses: ScopeListingStatus[]): string | null {
  let best: string | null = null;
  let bestT = -Infinity;
  for (const s of statuses) {
    const at = s.status.last_success_at;
    if (!at) continue;
    const t = new Date(at).getTime();
    if (!Number.isNaN(t) && t > bestT) {
      bestT = t;
      best = at;
    }
  }
  return best;
}

/** Scopes whose latest listing attempt failed. */
export function failedListings(statuses: ScopeListingStatus[]): ScopeListingStatus[] {
  return statuses.filter((s) => s.status.consecutive_failures > 0 && s.status.last_error != null);
}

// ---- Forms ------------------------------------------------------------------------------------

/** "", or a positive whole number; anything else is an error. */
export function parsePositiveInt(raw: string): { value: number | null; error: string | null } {
  const digits = raw.trim().replace(/[,_\s]/g, "");
  if (!digits) return { value: null, error: null };
  if (!/^\d+$/.test(digits)) return { value: null, error: t("modelCatalog.wholeNumber") };
  const n = Number(digits);
  if (n <= 0) return { value: null, error: t("modelCatalog.moreThanZero") };
  if (n > 4_294_967_295) return { value: null, error: t("modelCatalog.tooLarge") };
  return { value: n, error: null };
}

export interface ManualForm {
  model_id: string;
  display_name: string;
  context_window: string;
  max_output_tokens: string;
  capabilities: Partial<Record<Capability, Support>>;
}

export const EMPTY_MANUAL_FORM: ManualForm = { model_id: "", display_name: "", context_window: "", max_output_tokens: "", capabilities: {} };

export function manualFormFrom(e: CatalogEntry): ManualForm {
  const caps: Partial<Record<Capability, Support>> = {};
  for (const [c, v] of Object.entries(e.capabilities) as [Capability, CapabilityValue][]) {
    if (v.source === "manual") caps[c] = v.support;
  }
  return {
    model_id: e.model_id,
    display_name: e.display_name === e.model_id ? "" : e.display_name,
    context_window: e.context_window != null ? String(e.context_window) : "",
    max_output_tokens: e.max_output_tokens != null ? String(e.max_output_tokens) : "",
    capabilities: caps,
  };
}

export type ManualErrors = Partial<Record<"model_id" | "context_window" | "max_output_tokens", string>>;

export function validateManual(form: ManualForm): ManualErrors {
  const errors: ManualErrors = {};
  const id = form.model_id.trim();
  if (!id) errors.model_id = t("modelCatalog.enterModelId");
  else if (new TextEncoder().encode(id).length > MAX_MODEL_ID) errors.model_id = t("modelCatalog.maxBytes", { max: MAX_MODEL_ID });
  // eslint-disable-next-line no-control-regex
  else if (/[\u0000-\u001f\u007f-\u009f]/.test(id)) errors.model_id = t("modelCatalog.noControlChars");
  const cw = parsePositiveInt(form.context_window);
  if (cw.error) errors.context_window = cw.error;
  const mo = parsePositiveInt(form.max_output_tokens);
  if (mo.error) errors.max_output_tokens = mo.error;
  return errors;
}

function capabilityPairs(caps: Partial<Record<Capability, Support>>): [Capability, Support][] {
  return (Object.entries(caps) as [Capability, Support][]).filter(([, s]) => s === "yes" || s === "no");
}

export function toManualModel(form: ManualForm): ManualModel {
  return {
    model_id: form.model_id.trim(),
    display_name: form.display_name.trim() || null,
    context_window: parsePositiveInt(form.context_window).value,
    max_output_tokens: parsePositiveInt(form.max_output_tokens).value,
    capabilities: capabilityPairs(form.capabilities),
  };
}

/** Only the fields that changed. A cleared number becomes `null`. */
export function toManualPatch(before: CatalogEntry, form: ManualForm): ManualPatch {
  const patch: ManualPatch = {};
  const name = form.display_name.trim() || form.model_id.trim();
  if (name !== before.display_name) patch.display_name = name;
  const cw = parsePositiveInt(form.context_window).value;
  if (cw !== before.context_window) patch.context_window = cw;
  const mo = parsePositiveInt(form.max_output_tokens).value;
  if (mo !== before.max_output_tokens) patch.max_output_tokens = mo;
  const caps = capabilityPairs(form.capabilities).filter(([c, s]) => {
    const cur = before.capabilities[c];
    return !(cur && cur.source === "manual" && cur.support === s);
  });
  if (caps.length > 0) patch.capabilities = caps;
  return patch;
}

export interface LimitsForm {
  max_tokens: string;
  priority: string;
  /** `null`: every company. */
  companies: string[] | null;
}

export function limitsFormFrom(e: CatalogEntry): LimitsForm {
  return {
    max_tokens: e.settings.max_tokens_per_request != null ? String(e.settings.max_tokens_per_request) : "",
    priority: String(e.settings.priority),
    companies: e.settings.allowed_companies ? [...e.settings.allowed_companies] : null,
  };
}

export type LimitsErrors = Partial<Record<"max_tokens" | "priority" | "companies", string>>;

export function validateLimits(form: LimitsForm): LimitsErrors {
  const errors: LimitsErrors = {};
  const mt = parsePositiveInt(form.max_tokens);
  if (mt.error) errors.max_tokens = mt.error;
  const p = form.priority.trim();
  if (!/^-?\d+$/.test(p)) errors.priority = t("modelCatalog.wholeNumber");
  else if (Number(p) < PRIORITY_MIN || Number(p) > PRIORITY_MAX) errors.priority = t("modelCatalog.between", { min: PRIORITY_MIN, max: PRIORITY_MAX });
  if (form.companies != null && form.companies.length === 0) errors.companies = t("modelCatalog.pickCompany");
  return errors;
}

export function toLimitsPatch(before: CatalogEntry, form: LimitsForm): LimitsPatch {
  const patch: LimitsPatch = {};
  const mt = parsePositiveInt(form.max_tokens).value;
  if (mt !== before.settings.max_tokens_per_request) patch.max_tokens_per_request = mt;
  const p = Number(form.priority.trim());
  if (Number.isInteger(p) && p !== before.settings.priority) patch.priority = p;
  const sameCompanies =
    (form.companies == null && before.settings.allowed_companies == null) ||
    (form.companies != null &&
      before.settings.allowed_companies != null &&
      form.companies.length === before.settings.allowed_companies.length &&
      form.companies.every((c) => before.settings.allowed_companies!.includes(c)));
  if (!sameCompanies) patch.allowed_companies = form.companies ? [...form.companies] : null;
  return patch;
}

export function isEmptyPatch(p: object): boolean {
  return Object.keys(p).length === 0;
}

/** Short summary of a model's limits for the row, or null when it has none. */
export function limitsSummary(e: CatalogEntry, companyNames?: Map<string, string>): string | null {
  const parts: string[] = [];
  if (e.settings.max_tokens_per_request != null) parts.push(t("modelCatalog.maxTokensPerRequest", { tokens: formatTokens(e.settings.max_tokens_per_request) }));
  if (e.settings.allowed_companies != null) {
    const list = e.settings.allowed_companies;
    const names = companyNames ? list.map((id) => companyNames.get(id) ?? id) : null;
    parts.push(list.length === 0 ? t("modelCatalog.noCompany") : names && list.length <= 2 ? t("modelCatalog.onlyNames", { names: names.join(", ") }) : t("modelCatalog.onlyCount", { count: list.length }));
  }
  return parts.length ? parts.join(" · ") : null;
}

/** One line about a refresh. */
export function refreshSummary(result: { outcomes: { outcome: { outcome: string; added?: string[]; marked_unavailable?: string[] } }[] }): string {
  const failed = result.outcomes.filter((o) => o.outcome.outcome === "listing_failed").length;
  const ok = result.outcomes.length - failed;
  const added = result.outcomes.reduce((n, o) => n + (o.outcome.added?.length ?? 0), 0);
  const gone = result.outcomes.reduce((n, o) => n + (o.outcome.marked_unavailable?.length ?? 0), 0);
  if (result.outcomes.length === 0) return t("modelCatalog.noAccountsToRefresh");
  const parts = [plural("modelCatalog.refreshed", result.outcomes.length, { ok })];
  if (added) parts.push(plural("modelCatalog.newModels", added));
  if (gone) parts.push(t("modelCatalog.noLongerListed", { count: gone }));
  if (failed) parts.push(t("modelCatalog.failedCount", { count: failed }));
  return t("modelCatalog.sentence", { text: parts.join(", ") });
}
