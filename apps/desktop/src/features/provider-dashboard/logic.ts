/**
 * Pure logic for the provider dashboard: grouping and search, health and
 * status wording, billing and limit text, priority reordering, form
 * validation and payload building. No React, no I/O.
 */
import { providerNote } from "@/lib/providerNotes";
import { PAIRED_DEVICE } from "@/lib/api";
import { testBillingText } from "@/lib/api-connection";
import { formatLatency, formatUsd, formatUntil } from "@/lib/format";
import { formatNumber, localizeFields, plural, t } from "@/lib/i18n";
import type {
  AccountModel,
  AccountPatch,
  BalanceReport,
  BillingClaim,
  BillingClaimKind,
  ConnectionKind,
  ConnectionTestResult,
  FieldNeed,
  IsoDate,
  NewAccount,
  NewSubscription,
  PriorityUpdate,
  ProviderAccount,
  ProviderGroup,
  ProviderInfo,
  RateLimitReport,
  TestBilling,
  VendorLoginState,
} from "./types";
import { CONNECTION_KINDS, PROVIDER_GROUPS } from "./types";

export type Tone = "neutral" | "ok" | "warn" | "danger" | "accent";

// ---- Grouping and search ------------------------------------------------------------

export const GROUP_LABEL: Record<ProviderGroup, string> = {
  cloud: "Online AI services",
  aggregator: "Aggregators",
  local: "Local",
};
localizeFields(GROUP_LABEL, "providerDashboard.group", ["cloud", "aggregator", "local"]);

export const GROUP_HINT: Record<ProviderGroup, string> = {
  cloud: "Straight from the company that makes the model. That company charges you.",
  aggregator: "One key for many model makers. Billed by the aggregator.",
  local: "Runs on this computer or your own server. No per-token charge.",
};
localizeFields(GROUP_HINT, "providerDashboard.groupHint", ["cloud", "aggregator", "local"]);

/** The provider's accounts, most preferred first (lower priority number first, then name). */
export function accountsFor(kind: string, accounts: readonly ProviderAccount[]): ProviderAccount[] {
  return accounts
    .filter((a) => a.provider === kind)
    .sort((a, b) => a.priority - b.priority || a.display_name.localeCompare(b.display_name));
}

/** Case-insensitive match on the provider's name, kind and note, and on its account names. */
export function matchesQuery(provider: ProviderInfo, accounts: readonly ProviderAccount[], query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const hay = [provider.name, provider.kind.replace(/_/g, " "), provider.notes, ...accounts.filter((a) => a.provider === provider.kind).map((a) => a.display_name)];
  return hay.some((h) => h.toLowerCase().includes(q));
}

export interface ProviderSection {
  group: ProviderGroup;
  label: string;
  hint: string;
  providers: ProviderInfo[];
}

/**
 * Providers by group (Cloud, Aggregators, Local, always in that order),
 * filtered by the search. Within a group, providers with accounts come first,
 * then by name. Empty groups are left out.
 */
export function groupProviders(providers: readonly ProviderInfo[], accounts: readonly ProviderAccount[], query: string): ProviderSection[] {
  const count = (kind: string) => accounts.filter((a) => a.provider === kind).length;
  return PROVIDER_GROUPS.map((group) => ({
    group,
    label: GROUP_LABEL[group],
    hint: GROUP_HINT[group],
    providers: providers
      // Another PC is linked on the Bridge Network page, so it is no service to add here.
      .filter((p) => p.group === group && (p.kind !== PAIRED_DEVICE || count(p.kind) > 0) && matchesQuery(p, accounts, query))
      .sort((a, b) => Number(count(b.kind) > 0) - Number(count(a.kind) > 0) || a.name.localeCompare(b.name)),
  })).filter((s) => s.providers.length > 0);
}

// ---- Health ---------------------------------------------------------------------

export type HealthState = "disabled" | "ok" | "rate_limited" | "out_of_credits" | "sign_in" | "provider_down" | "degraded" | "unchecked";

export interface HealthView {
  state: HealthState;
  /** Short label, e.g. "Rate limited until 14:05". */
  label: string;
  tone: Tone;
  /** One line of advice, or the backend's message. */
  detail: string | null;
}

const RATE_KINDS = new Set(["rate_limited"]);
const CREDIT_KINDS = new Set(["quota_exhausted"]);
const SIGN_IN_KINDS = new Set(["auth", "missing_credential"]);
const DOWN_KINDS = new Set(["server", "network", "timeout"]);

function clock(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return t("providerDashboard.later");
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/**
 * The account's health in plain words. Only the latest failure counts, and
 * only while the account is not healthy. Never colour alone: every state has
 * its own label.
 */
export function accountHealth(account: ProviderAccount, now: Date = new Date()): HealthView {
  if (!account.enabled) return { state: "disabled", label: t("providerDashboard.health.disabled"), tone: "neutral", detail: t("providerDashboard.health.disabledDetail") };
  const h = account.health;
  const until = h.unavailable_until && new Date(h.unavailable_until).getTime() > now.getTime() ? h.unavailable_until : null;
  const kind = h.status === "healthy" ? null : h.last_error_kind;
  if (kind && RATE_KINDS.has(kind)) {
    return until
      ? { state: "rate_limited", label: t("providerDashboard.health.rateLimitedUntil", { time: clock(until) }), tone: "warn", detail: formatUntil(until, now) === "now" ? t("providerDashboard.health.skipBriefly") : t("providerDashboard.health.skipUntil", { when: formatUntil(until, now) }) }
      : { state: "rate_limited", label: t("providerDashboard.health.rateLimited"), tone: "warn", detail: t("providerDashboard.health.rateLimitedDetail") };
  }
  if (kind && CREDIT_KINDS.has(kind)) return { state: "out_of_credits", label: t("providerDashboard.health.outOfCredits"), tone: "danger", detail: t("providerDashboard.health.outOfCreditsDetail") };
  if (kind && SIGN_IN_KINDS.has(kind)) return { state: "sign_in", label: t("providerDashboard.health.signIn"), tone: "danger", detail: t("providerDashboard.health.signInDetail") };
  if (kind && DOWN_KINDS.has(kind)) {
    return h.status === "unavailable"
      ? { state: "provider_down", label: until ? t("providerDashboard.health.downRetry", { time: clock(until) }) : t("providerDashboard.health.down"), tone: "danger", detail: t("providerDashboard.health.downDetail") }
      : { state: "degraded", label: t("providerDashboard.health.recentErrors"), tone: "warn", detail: h.last_error };
  }
  if (h.status === "unavailable") return { state: "provider_down", label: t("providerDashboard.health.unavailable"), tone: "danger", detail: h.last_error };
  if (h.status === "degraded") return { state: "degraded", label: t("providerDashboard.health.recentErrors"), tone: "warn", detail: h.last_error };
  if (h.status === "healthy") return { state: "ok", label: t("providerDashboard.health.ok"), tone: "ok", detail: null };
  return { state: "unchecked", label: t("providerDashboard.notChecked"), tone: "neutral", detail: t("providerDashboard.health.uncheckedDetail") };
}

export interface ProviderStatusView {
  label: string;
  tone: Tone;
}

/** Connection status of a provider card, from its accounts. */
export function providerStatus(accounts: readonly ProviderAccount[], now: Date = new Date()): ProviderStatusView {
  if (accounts.length === 0) return { label: t("providerDashboard.status.notConnected"), tone: "neutral" };
  const enabled = accounts.filter((a) => a.enabled);
  if (enabled.length === 0) return { label: t("providerDashboard.status.allDisabled"), tone: "neutral" };
  const states = enabled.map((a) => accountHealth(a, now).state);
  const ok = states.filter((s) => s === "ok").length;
  const bad = states.filter((s) => s === "out_of_credits" || s === "sign_in" || s === "provider_down").length;
  const warn = states.filter((s) => s === "rate_limited" || s === "degraded").length;
  if (bad === enabled.length) return { label: t("providerDashboard.status.notWorking"), tone: "danger" };
  if (bad > 0 || warn > 0) return { label: ok > 0 ? t("providerDashboard.status.connectedAttention") : t("providerDashboard.status.attention"), tone: "warn" };
  if (ok > 0) return { label: t("providerDashboard.status.connected"), tone: "ok" };
  return { label: t("providerDashboard.notChecked"), tone: "neutral" };
}

export function accountCountLabel(n: number): string {
  return n === 0 ? t("providerDashboard.noConnections") : plural("providerDashboard.connections", n);
}

// ---- Warnings -------------------------------------------------------------------

const SUBSCRIPTION_WORDS = /\b(subscription|subscriptions|plan|plans|coding plan|chatgpt plus|claude\.ai|pro)\b/i;

/**
 * Sentences of the descriptor's note that say a subscription or coding plan
 * cannot be used here. `null` when the note says nothing of the kind.
 */
export function subscriptionWarning(notes: string): string | null {
  const sentences = notes
    .split(/(?<=[.!?])\s+/)
    .map((s) => s.trim())
    .filter(Boolean);
  const hits = sentences.filter((s) => SUBSCRIPTION_WORDS.test(s) && /\b(not|no|cannot|can't|doesn't|does not|isn't|separate)\b/i.test(s));
  return hits.length ? hits.join(" ") : null;
}

/**
 * The banner on a vendor whose subscription cannot be used through an API
 * key. When the vendor's own app allows sign-in, it points there instead.
 */
export function subscriptionBanner(provider: Pick<ProviderInfo, "kind" | "name" | "notes" | "vendor_login">): string | null {
  const english = subscriptionWarning(provider.notes);
  if (!english) return null;
  const note = providerNote(provider);
  // In a translated note the first sentence says what the key is; the rest is the warning.
  const warning = note === provider.notes ? english : note.split(/(?<=[.!?])\s+/).slice(1).join(" ");
  const login = provider.vendor_login;
  if (login?.allowed) return t("providerDashboard.useSubscription", { warning, app: login.app_name });
  return warning;
}

// ---- Connection kinds -------------------------------------------------------------------

export const CONNECTION_LABEL: Record<ConnectionKind, string> = {
  api_key: "API key",
  subscription: "Sign in with your account",
  local: "Local model",
};
localizeFields(CONNECTION_LABEL, "providerDashboard.connection", ["api_key", "subscription", "local"]);

/** Short form for account rows. */
export const CONNECTION_BADGE: Record<ConnectionKind, string> = {
  api_key: "API key",
  subscription: "Signed in",
  local: "Local",
};
localizeFields(CONNECTION_BADGE, "providerDashboard.badge", ["api_key", "subscription", "local"]);

export const LOGIN_STATE_LABEL: Record<VendorLoginState, string> = {
  signed_in: "Signed in",
  not_signed_in: "Not signed in",
  app_not_installed: "App not installed",
  not_allowed: "Not allowed by the company's terms",
  key_set: "Key saved",
  key_not_set: "No key saved",
  unknown: "Sign-in state unknown",
};
localizeFields(LOGIN_STATE_LABEL, "providerDashboard.login", Object.keys(LOGIN_STATE_LABEL) as VendorLoginState[]);

export const LOGIN_STATE_TONE: Record<VendorLoginState, Tone> = {
  signed_in: "ok",
  not_signed_in: "neutral",
  app_not_installed: "warn",
  not_allowed: "danger",
  key_set: "ok",
  key_not_set: "neutral",
  unknown: "neutral",
};

/** The app is ready to run work: signed in (or, for a CLI run with a key, a key is saved). */
export const loginReady = (state: VendorLoginState) => state === "signed_in" || state === "key_set";

export interface ConnectionOption {
  kind: ConnectionKind;
  label: string;
  disabled: boolean;
  /** Why it is disabled. */
  reason: string | null;
}

/**
 * The kinds "Add" offers for this vendor, in a fixed order. Sign-in is
 * listed whenever the vendor has an official app, and disabled with the
 * reason when its terms do not allow it.
 */
export function connectionOptions(provider: Pick<ProviderInfo, "name" | "connection_kinds" | "vendor_login">): ConnectionOption[] {
  const kinds = new Set(provider.connection_kinds);
  if (provider.vendor_login) kinds.add("subscription");
  return CONNECTION_KINDS.filter((k) => kinds.has(k)).map((kind) => {
    if (kind === "subscription") {
      const login = provider.vendor_login;
      const allowed = login != null && login.allowed && provider.connection_kinds.includes("subscription");
      return { kind, label: CONNECTION_LABEL[kind], disabled: !allowed, reason: allowed ? null : notAllowedText(provider) };
    }
    return { kind, label: CONNECTION_LABEL[kind], disabled: false, reason: null };
  });
}

export function defaultConnection(provider: Pick<ProviderInfo, "name" | "connection_kinds" | "vendor_login">): ConnectionKind {
  return connectionOptions(provider).find((o) => !o.disabled)?.kind ?? "api_key";
}

export function notAllowedText(provider: Pick<ProviderInfo, "name" | "vendor_login">): string {
  const reason = provider.vendor_login?.not_allowed_reason?.trim();
  const text = t("providerDashboard.notAllowed", { name: provider.name });
  return reason ? `${text} ${reason}` : text;
}

/** The promise made by a sign-in connection, in the vendor's own terms. */
export function vendorLoginText(provider: Pick<ProviderInfo, "name" | "vendor_login">): string {
  const app = provider.vendor_login?.app_name;
  return app ? t("providerDashboard.vendorLoginApp", { name: provider.name, app }) : t("providerDashboard.vendorLogin", { name: provider.name });
}

// ---- Billing facts -------------------------------------------------------------------

export const BILLING_LABEL: Record<BillingClaimKind, string> = {
  free_tier: "Free tier",
  trial_credit: "Trial credit",
  paid_only: "Paid only",
  pay_as_you_go: "Pay as you go",
  local: "Free to run",
};
localizeFields(BILLING_LABEL, "providerDashboard.billing", Object.keys(BILLING_LABEL) as BillingClaimKind[]);


/** "2026-12-18" -> "18 Dec 2026". Anything else is returned as given. */
export function formatCheckedOn(date: IsoDate): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!m) return date;
  const index = Number(m[2]) - 1;
  if (index < 0 || index > 11) return date;
  return t("providerDashboard.checkedOnDate", { day: String(Number(m[3])), month: t(`providerDashboard.month${index}`), year: m[1] ?? "" });
}

/** "Free tier: 50 requests a day, a promotion that can end." Only the provider's own words, plus the may-end flag. */
export function describeBillingClaim(claim: BillingClaim): string {
  const text = claim.text.trim().replace(/[.\s]+$/, "");
  return t(claim.may_end ? "providerDashboard.claimMayEnd" : "providerDashboard.claim", { label: BILLING_LABEL[claim.kind], text });
}

export const BILLING_NOT_DOCUMENTED = "We have no information. Check the AI service's price page.";

// ---- Connection test ---------------------------------------------------------------

/**
 * Whether the test is billed, always shown next to the button before it is
 * clicked. `costs` marks every case that is not known to be free of charge.
 */
export function testCostNote(billing: TestBilling, connection: ConnectionKind = "api_key", appName: string | null = null): { text: string; costs: boolean } {
  if (connection === "subscription") {
    return { text: t("providerDashboard.cost.subscription", { app: appName ?? t("providerDashboard.vendorApp") }), costs: true };
  }
  return { text: testBillingText(billing), costs: billing !== "not_billed" };
}

// ---- Credits and limits -------------------------------------------------------------

export const BALANCE_NOT_AVAILABLE = "This AI service does not show it";
export const RATE_LIMITS_NOT_PUBLISHED = "Not published";

/** Remaining credits, or the plain "not available" line. Never estimated. */
export function balanceText(provider: Pick<ProviderInfo, "balance_api">, report: BalanceReport | null): string {
  if (!provider.balance_api || report?.kind === "not_available") return t("providerDashboard.balanceNotAvailable");
  if (!report) return t("providerDashboard.checking");
  if (report.currency.toUpperCase() === "USD") return t("providerDashboard.left", { amount: formatUsd(report.remaining) });
  return t("providerDashboard.left", { amount: `${formatNumber(report.remaining)} ${report.currency}` });
}

export interface RateLimitRow {
  label: string;
  value: string;
}

/** Rows for the limits list; empty means "Not published". */
export function rateLimitRows(report: RateLimitReport | null, now: Date = new Date()): RateLimitRow[] {
  if (!report || report.source === "none") return [];
  return report.windows
    .filter((w) => w.limit != null || w.remaining != null)
    .map((w) => {
      const parts: string[] = [];
      if (w.remaining != null && w.limit != null) parts.push(t("providerDashboard.ofLeft", { remaining: formatNumber(w.remaining), limit: formatNumber(w.limit) }));
      else if (w.limit != null) parts.push(formatNumber(w.limit));
      else if (w.remaining != null) parts.push(t("providerDashboard.left", { amount: formatNumber(w.remaining) }));
      if (w.resets_at) parts.push(t("providerDashboard.resets", { when: formatUntil(w.resets_at, now) }));
      return { label: w.label, value: parts.join(", ") };
    });
}

export function rateLimitSourceText(report: RateLimitReport | null): string | null {
  if (!report) return null;
  if (report.source === "response_headers") return t("providerDashboard.limitsFromResponse");
  if (report.source === "documentation") return t("providerDashboard.limitsFromDocs");
  return null;
}

// ---- Spending cap -----------------------------------------------------------------

/** Empty -> null (no cap); a non-negative amount -> number; anything else -> "invalid". */
export function parseSpendCap(text: string): number | null | "invalid" {
  const raw = text.trim().replace(/^\$/, "").replace(/,/g, "");
  if (!raw) return null;
  if (!/^\d+(\.\d{1,2})?$/.test(raw)) return "invalid";
  return Number(raw);
}

export interface CapView {
  text: string;
  /** 0..1 of the cap used, or null when unknown or uncapped. */
  used: number | null;
  tone: Tone;
}

/** Cap and spend this month, coloured by what is left (ok at 30% or more, warn below, danger below 10%). */
export function spendCapView(account: Pick<ProviderAccount, "monthly_limit_usd" | "month_spend_usd"> & { connection?: ConnectionKind }): CapView {
  if (account.connection === "subscription") return { text: t("providerDashboard.cap.subscription"), used: null, tone: "neutral" };
  const cap = account.monthly_limit_usd;
  const spent = account.month_spend_usd;
  if (cap == null) return { text: spent == null ? t("providerDashboard.cap.none") : t("providerDashboard.cap.noneSpent", { spent: formatUsd(spent) }), used: null, tone: "neutral" };
  if (spent == null) return { text: t("providerDashboard.cap.unknownSpend", { cap: formatUsd(cap) }), used: null, tone: "neutral" };
  const used = cap === 0 ? 1 : Math.min(1, spent / cap);
  const left = 1 - used;
  return { text: t("providerDashboard.cap.spentOf", { spent: formatUsd(spent), cap: formatUsd(cap) }), used, tone: left < 0.1 ? "danger" : left < 0.3 ? "warn" : "ok" };
}

// ---- Model limits -------------------------------------------------------------------

/** Empty -> null (provider's own limit); a positive whole number up to the provider's limit -> number. */
export function parseMaxTokens(text: string, providerMax: number | null): { value: number | null } | { error: string } {
  const raw = text.trim().replace(/[,_\s]/g, "");
  if (!raw) return { value: null };
  if (!/^\d+$/.test(raw) || Number(raw) < 1) return { error: t("providerDashboard.maxTokensWhole") };
  const n = Number(raw);
  if (providerMax != null && n > providerMax) return { error: t("providerDashboard.maxTokensProvider", { max: formatNumber(providerMax) }) };
  return { value: n };
}

export function modelLimitText(model: AccountModel): string {
  if (model.max_tokens_per_request != null) return t("providerDashboard.maxPerRequest", { max: formatNumber(model.max_tokens_per_request) });
  if (model.provider_max_output_tokens != null) return t("providerDashboard.providerLimit", { max: formatNumber(model.provider_max_output_tokens) });
  return t("providerDashboard.noLimit");
}

// ---- Priority -------------------------------------------------------------------------

export function moveItem<T>(list: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || from >= list.length) return [...list];
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(Math.max(0, Math.min(to, next.length)), 0, item as T);
  return next;
}

/**
 * New priorities after moving one account within its provider. The accounts
 * keep the priority values they already hold between them (so their place
 * relative to other providers' accounts does not change); duplicates are
 * spread out by one. Only changed accounts are returned.
 */
export function reorderPriorities(ordered: readonly ProviderAccount[], from: number, to: number): PriorityUpdate[] {
  const slots = ordered.map((a) => a.priority).sort((a, b) => a - b);
  for (let i = 1; i < slots.length; i++) {
    const prev = slots[i - 1] as number;
    if ((slots[i] as number) <= prev) slots[i] = prev + 1;
  }
  return moveItem(ordered, from, to)
    .map((a, i) => ({ account_id: a.id, priority: slots[i] as number, before: a.priority }))
    .filter((u) => u.priority !== u.before)
    .map(({ account_id, priority }) => ({ account_id, priority }));
}

/** Screen-reader announcement after a connection is moved in the priority order. */
export function movedText(name: string, to: number, count: number): string {
  return t("providerDashboard.moved", { name, position: to + 1, count: String(count) });
}

/** The connection test result in words: shown under the button and announced. */
export function testResultText(test: ConnectionTestResult): string {
  if (!test.ok) return test.message ? t("providerDashboard.test.failedWith", { message: test.message }) : t("providerDashboard.test.failed");
  const models = test.models_found != null ? plural("providerDashboard.test.models", test.models_found) : "";
  const latency = test.latency_ms != null ? t("providerDashboard.test.latency", { latency: formatLatency(test.latency_ms) }) : "";
  return t("providerDashboard.test.connected", { models, latency });
}


// ---- Account form -----------------------------------------------------------------------

export interface AccountForm {
  connection: ConnectionKind;
  displayName: string;
  baseUrl: string;
  /** Region or site id; only picks `base_url` (the region itself is not stored). */
  region: string;
  /** Put into `base_url_template`; not stored on its own. */
  cloudflareAccountId: string;
  monthlyLimit: string;
}

export type FormErrors = Partial<Record<keyof AccountForm | "apiKey", string>>;

/** Whether the form shows API-key-style fields (key, address, region, cap). */
export const usesKeyFields = (connection: ConnectionKind) => connection !== "subscription";

export const shows = (need: FieldNeed) => need !== "hidden";

const orNull = (s: string) => s.trim() || null;
const ACCOUNT_ID_SLOT = "{account_id}";
const escapeRegExp = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The region whose address the account uses, read back from `base_url` (`null` = none of them). */
export function regionOf(provider: Pick<ProviderInfo, "setup" | "default_base_url">, baseUrl: string | null): string | null {
  const url = baseUrl ?? provider.default_base_url;
  return provider.setup.regions.find((r) => r.base_url === url)?.id ?? null;
}

/** The Cloudflare account id inside `base_url`, matched against `base_url_template`. */
export function cloudflareIdOf(provider: Pick<ProviderInfo, "base_url_template">, baseUrl: string | null): string | null {
  const t = provider.base_url_template;
  if (!t || !baseUrl || !t.includes(ACCOUNT_ID_SLOT)) return null;
  const [before = "", after = ""] = t.split(ACCOUNT_ID_SLOT);
  const m = new RegExp(`^${escapeRegExp(before)}([^/]+)${escapeRegExp(after)}$`).exec(baseUrl);
  return m?.[1] ?? null;
}

/**
 * The `base_url` the form stands for: the chosen region's address, the
 * Cloudflare template filled with the account id, or the typed address.
 * `null` = the provider's default.
 */
export function formBaseUrl(form: AccountForm, provider: ProviderInfo): string | null {
  const s = provider.setup;
  if (s.regions.length > 0) {
    const region = s.regions.find((r) => r.id === form.region);
    if (region) return region.base_url === provider.default_base_url ? null : region.base_url;
  }
  const cf = form.cloudflareAccountId.trim();
  if (shows(s.cloudflare_account_id) && provider.base_url_template?.includes(ACCOUNT_ID_SLOT)) {
    return cf ? provider.base_url_template.replace(ACCOUNT_ID_SLOT, cf) : null;
  }
  return shows(s.base_url) ? orNull(form.baseUrl) : null;
}

export function emptyForm(provider: ProviderInfo, account: ProviderAccount | null): AccountForm {
  return {
    connection: account?.connection ?? defaultConnection(provider),
    displayName: account?.display_name ?? "",
    baseUrl: account?.base_url ?? "",
    region: (account ? regionOf(provider, account.base_url) : null) ?? provider.setup.regions[0]?.id ?? "",
    cloudflareAccountId: (account ? cloudflareIdOf(provider, account.base_url) : null) ?? "",
    monthlyLimit: account?.monthly_limit_usd != null ? String(account.monthly_limit_usd) : "",
  };
}

/**
 * Form problems. `keyEntered` says whether the password field has text; the
 * key itself is never passed around for validation.
 */
export function validateAccountForm(form: AccountForm, provider: ProviderInfo, opts: { account: ProviderAccount | null; keyEntered: boolean }): FormErrors {
  const e: FormErrors = {};
  const s = provider.setup;
  if (!form.displayName.trim()) e.displayName = t("providerDashboard.form.nameRequired");
  const option = connectionOptions(provider).find((o) => o.kind === form.connection);
  if (!option) e.connection = t("providerDashboard.form.chooseConnection");
  else if (option.disabled) e.connection = option.reason ?? t("providerDashboard.form.notAvailable");
  // A sign-in connection has no key, address or cap of its own.
  if (form.connection === "subscription") return e;
  if (s.api_key === "required" && !opts.account && !opts.keyEntered) e.apiKey = t("providerDashboard.form.needsKey", { name: provider.name });
  if (opts.account && !opts.keyEntered && needsKeyForServerChange(form, provider, opts.account)) {
    e.apiKey = t("providerDashboard.form.keyNewAddress");
  }
  const url = form.baseUrl.trim();
  if (shows(s.base_url) && s.regions.length === 0 && !shows(s.cloudflare_account_id)) {
    if (url && !/^https?:\/\/[^\s/]+\S*$/i.test(url)) e.baseUrl = t("providerDashboard.form.badUrl");
    else if (!url && s.base_url === "required") e.baseUrl = t("providerDashboard.form.needsUrl");
  }
  if (s.regions.length > 0 && !s.regions.some((r) => r.id === form.region)) e.region = t("providerDashboard.form.chooseRegion", { label: (s.region_label ?? t("providerDashboard.form.region")).toLowerCase() });
  const cf = form.cloudflareAccountId.trim();
  if (shows(s.cloudflare_account_id)) {
    if (cf && !/^[0-9a-f]{32}$/i.test(cf)) e.cloudflareAccountId = t("providerDashboard.form.cfFormat");
    else if (!cf && s.cloudflare_account_id === "required") e.cloudflareAccountId = t("providerDashboard.form.cfRequired");
    else if (cf && !provider.base_url_template?.includes(ACCOUNT_ID_SLOT)) e.cloudflareAccountId = t("providerDashboard.form.cfNoTemplate");
  }
  if (parseSpendCap(form.monthlyLimit) === "invalid") e.monthlyLimit = t("providerDashboard.form.badCap");
  return e;
}

export const hasErrors = (e: FormErrors) => Object.keys(e).length > 0;

/**
 * The `NewAccount` to send (API-key and local connections). Every value is a
 * field the gateway stores; region and Cloudflare id travel as `base_url`.
 * `apiKey` is read from the password field at submit and not kept.
 */
export function buildNewAccount(form: AccountForm, provider: ProviderInfo, apiKey: string | null): NewAccount {
  const cap = parseSpendCap(form.monthlyLimit);
  return {
    provider: provider.kind,
    display_name: form.displayName.trim(),
    base_url: formBaseUrl(form, provider),
    api_key: shows(provider.setup.api_key) && apiKey?.trim() ? apiKey.trim() : null,
    account_group: null,
    priority: null,
    monthly_limit_usd: cap === "invalid" ? null : cap,
  };
}

/** The `NewSubscription` to send for a sign-in connection. `null` when the vendor has no app to sign in with. */
export function buildNewSubscription(form: AccountForm, provider: ProviderInfo): NewSubscription | null {
  const login = provider.vendor_login;
  if (!login) return null;
  return { provider: provider.kind, agent_id: login.agent_id, display_name: form.displayName.trim() };
}

/** Only the fields that changed. A replacement key is added only when one was typed. */
export function buildPatch(form: AccountForm, provider: ProviderInfo, account: ProviderAccount, apiKey: string | null): AccountPatch {
  const p: AccountPatch = {};
  const name = form.displayName.trim();
  if (name !== account.display_name) p.display_name = name;
  if (account.connection === "subscription") return p;
  const url = formBaseUrl(form, provider);
  if (url !== account.base_url) p.base_url = url;
  const cap = parseSpendCap(form.monthlyLimit);
  if (cap !== "invalid" && cap !== account.monthly_limit_usd) p.monthly_limit_usd = cap;
  if (apiKey?.trim()) p.api_key = apiKey.trim();
  return p;
}

/** Changing the server of an account with a saved key needs the key again (the backend refuses otherwise). */
export function needsKeyForServerChange(form: AccountForm, provider: ProviderInfo, account: ProviderAccount): boolean {
  return account.has_secret && formBaseUrl(form, provider) !== account.base_url;
}
