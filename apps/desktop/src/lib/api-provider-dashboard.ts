/**
 * The provider dashboard's adapter (features/provider-dashboard/README.md,
 * "Wiring steps"). Maps the existing commands onto `ProviderDashboardApi`:
 * gateway accounts (`accounts_list`, `account_*`, `models_*`), the model
 * catalogue for per-model limits, `usage_summary` for this month's spend,
 * `test_connection` for the connection test, and the vendor-app specs
 * (`ext_agent_*`) for "Sign in with your account" connections.
 *
 * Fields the backend does not have yet get the defaults the README states:
 * no billing claims ("Not documented"), no balance API, no status page, no
 * rate limits. Nothing is invented. Module-level so its identity is stable.
 */
import type {
  AccountModel,
  ConnectionTestResult,
  ExternalAgent,
  ProviderAccount as DashAccount,
  ProviderDashboardApi,
  ProviderGroup,
  ProviderInfo,
  RegionOption,
  SetupFields,
  VendorLoginInfo,
  VendorLoginState,
} from "@/features/provider-dashboard/types";
import type { CatalogEntry, ModelPage } from "@/features/model-catalog/types";
import { api, call, toAppError, type ModelEntry, type ProviderAccount, type ProviderDescriptor } from "./api";
import { connectionApi, needsPaidConsent, normalizeTestReport, plannedTestBilling, type KeyTest } from "./api-connection";
import { vendorSignInApi } from "./api-vendor-sign-in";
import type { ObservedUsage } from "./ext-usage";
import { t } from "./i18n";

// ---- Vendor apps (src-tauri commands/ext_agents.rs over aai-extagent) -------------
// Only the fields this adapter reads. Until those commands are connected they
// fail, and the dashboard then offers no sign-in rather than guessing one.

/** `Allowance` (serde tag `status`). */
type Allowance = { status: "allowed" } | { status: "not_allowed"; reason: string } | { status: "unclear"; reason: string };

/** `ConnectionStatus` (serde tag `state`). */
export type ConnectionStatus =
  | { state: "signed_in" }
  | { state: "not_signed_in" }
  | { state: "key_set" }
  | { state: "key_not_set" }
  | { state: "cli_missing"; looked_for: string }
  | { state: "not_allowed_by_vendor_terms"; mode: string; reason: string }
  | { state: "unclear_ask_vendor"; mode: string; reason: string }
  | { state: "visible_terminal_only" }
  | { state: "unknown"; reason: string };

/** `ExternalAgentSpec`; fields not named here are kept as they came and sent back unchanged. */
export interface ExtAgentSpec {
  id: string;
  display_name: string;
  /** A further account of the app with this id. */
  account_of?: string;
  auth: { mode: "vendor_login" | "api_key"; vendor_login: Allowance; terms_source: string; [key: string]: unknown };
  [key: string]: unknown;
}

/** `aai_app::ext_agents::ExtAgentView`, the fields read here. */
export interface ExtAgentView {
  spec: ExtAgentSpec;
  saved: boolean;
  enabled: boolean;
  detection: { installed: boolean; version: string | null };
  connection: ConnectionStatus;
  /** Absent from older backends; null when the CLI never reported its usage. */
  usage?: ObservedUsage | null;
}

const extAgentsApi = {
  list: () => call<ExtAgentView[]>("ext_agents_list"),
  status: (id: string) => call<ExtAgentView>("ext_agent_status", { id }),
  save: (spec: ExtAgentSpec) => call<unknown>("ext_agent_save", { spec }),
  setEnabled: (id: string, enabled: boolean) => call<unknown>("ext_agent_set_enabled", { id, enabled }),
  remove: (id: string) => call<boolean>("ext_agent_remove", { id }),
  openLogin: (id: string) => call<unknown>("ext_agent_open_login", { id }),
};

/** `ProviderDescriptor` as the backend sends it: `api.ts` mirrors only part of it. */
type DescriptorWire = ProviderDescriptor & {
  base_url_template?: string | null;
  regions?: RegionOption[];
  key_test?: KeyTest | null;
  plans_not_to_use?: string | null;
  adapter_ready?: boolean;
};

/** Aggregators (README "Backend fields still missing"); everything else not local is "cloud". */
const AGGREGATORS = new Set(["open_router", "hugging_face", "vercel_ai_gateway", "litellm", "cloudflare_workers_ai", "baseten", "requesty", "nano_gpt", "pollinations"]);

/** Vendor-app spec id -> provider kind. The spec itself has no provider. */
const SPEC_PROVIDER: Record<string, string> = {
  "claude-code": "anthropic",
  antigravity: "gemini",
  "gemini-cli": "gemini",
  "mistral-vibe": "mistral",
};

export function groupOf(d: Pick<ProviderDescriptor, "kind" | "local">): ProviderGroup {
  if (d.local) return "local";
  return AGGREGATORS.has(d.kind) ? "aggregator" : "cloud";
}

export function setupOf(d: DescriptorWire): SetupFields {
  const regions = d.regions ?? [];
  const cloudflare = d.base_url_template?.includes("{account_id}") ?? false;
  return {
    api_key: d.requires_api_key ? "required" : d.local || d.kind === "custom" ? "optional" : "hidden",
    // Needed where there is no default address; optional for local servers on another port.
    base_url: d.default_base_url == null ? "required" : d.local ? "optional" : "hidden",
    regions,
    region_label: null,
    azure_deployments: "hidden",
    cloudflare_account_id: cloudflare ? "required" : "hidden",
    api_key_page_url: null,
  };
}

const isVendorLogin = (v: ExtAgentView) => v.spec.auth.mode === "vendor_login";
/** A further account of an app belongs to the same service as the app's first one. */
const providerOf = (v: ExtAgentView): string | undefined => SPEC_PROVIDER[v.spec.account_of ?? v.spec.id];

/** The vendor app that signs in with a subscription for this provider, if any. */
export function vendorLoginOf(kind: string, views: readonly ExtAgentView[]): VendorLoginInfo | null {
  const v = views.find((x) => isVendorLogin(x) && SPEC_PROVIDER[x.spec.id] === kind);
  if (!v) return null;
  const allowance = v.spec.auth.vendor_login;
  return {
    agent_id: v.spec.id,
    app_name: v.spec.display_name,
    allowed: allowance.status === "allowed",
    not_allowed_reason: allowance.status === "allowed" ? null : allowance.reason,
    terms_source: v.spec.auth.terms_source || null,
  };
}

export function toProviderInfo(d: DescriptorWire, views: readonly ExtAgentView[]): ProviderInfo {
  const vendor_login = vendorLoginOf(d.kind, views);
  return {
    kind: d.kind,
    name: d.name,
    protocol: d.protocol,
    default_base_url: d.default_base_url,
    requires_api_key: d.requires_api_key,
    local: d.local,
    notes: d.notes,
    base_url_template: d.base_url_template ?? null,
    adapter_ready: d.adapter_ready ?? true,
    plans_not_to_use: d.plans_not_to_use ?? null,
    group: groupOf(d),
    status_page_url: null,
    setup: setupOf(d),
    test_billing: plannedTestBilling(d),
    balance_api: false,
    billing: [],
    connection_kinds: d.local ? ["local"] : vendor_login ? ["api_key", "subscription"] : ["api_key"],
    vendor_login,
  };
}

export function loginState(c: ConnectionStatus): VendorLoginState {
  switch (c.state) {
    case "signed_in":
    case "not_signed_in":
    case "key_set":
    case "key_not_set":
    case "unknown":
      return c.state;
    case "cli_missing":
      return "app_not_installed";
    case "not_allowed_by_vendor_terms":
      return "not_allowed";
    default:
      return "unknown";
  }
}

function loginMessage(c: ConnectionStatus): string | null {
  if (c.state === "cli_missing") return c.looked_for;
  if ("reason" in c) return c.reason;
  return null;
}

/** Start of the current UTC month, for this month's spend. */
export function monthStart(now: Date = new Date()): string {
  return new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1)).toISOString();
}

/** Per-request token caps from the catalogue, by model id, for one account. */
async function tokenCaps(accountId: string): Promise<Map<string, number | null>> {
  const caps = new Map<string, number | null>();
  for (let offset = 0, page = 0; page < 20; page++) {
    const p = await call<ModelPage>("catalog_search", { query: { account: accountId, limit: 200, offset } });
    for (const e of p.items as CatalogEntry[]) caps.set(e.model_id, e.settings.max_tokens_per_request);
    if (!p.has_more) break;
    offset += p.items.length;
  }
  return caps;
}

function toModel(m: ModelEntry, caps: Map<string, number | null>): AccountModel {
  return {
    model_id: m.info.model_id,
    display_name: m.info.display_name || m.info.model_id,
    available: m.available,
    enabled: !m.overrides.disabled,
    max_tokens_per_request: caps.get(m.info.model_id) ?? null,
    provider_max_output_tokens: m.info.max_output_tokens ?? null,
  };
}

async function decorate(a: ProviderAccount, local: boolean): Promise<DashAccount> {
  const [models, caps, spend] = await Promise.all([
    api.modelsList(a.id),
    // The catalogue may not know the account yet; the caps then read as "provider's own limit".
    tokenCaps(a.id).catch(() => new Map<string, number | null>()),
    api.usageSummary(monthStart(), a.id).then(
      (s) => s.known_cost_usd,
      () => null,
    ),
  ]);
  return { ...a, connection: local ? "local" : a.auth_method === "oauth" ? "subscription" : "api_key", month_spend_usd: spend, models: models.map((m) => toModel(m, caps)) };
}

function subscriptionRow(v: ExtAgentView, provider: string, priority: number): DashAccount {
  return {
    id: v.spec.id,
    provider,
    display_name: v.spec.display_name,
    auth_method: "none",
    base_url: null,
    has_secret: false,
    account_group: null,
    priority,
    enabled: v.enabled,
    monthly_limit_usd: null,
    default_model: null,
    health: {
      status: v.connection.state === "signed_in" ? "healthy" : "unknown",
      last_success_at: null,
      last_error_at: null,
      last_error_kind: null,
      last_error: null,
      consecutive_failures: 0,
      unavailable_until: null,
    },
    created_at: "",
    updated_at: "",
    connection: "subscription",
    month_spend_usd: null,
    models: [],
  };
}

const descriptors = () => call<DescriptorWire[]>("provider_catalog");
const savedLogins = async () => (await extAgentsApi.list()).filter((v) => v.saved && isVendorLogin(v) && providerOf(v) != null);

async function listAccounts(): Promise<DashAccount[]> {
  const [accounts, catalog, logins] = await Promise.all([api.accountsList(), descriptors(), savedLogins().catch((): ExtAgentView[] => [])]);
  const localKinds = new Set(catalog.filter((d) => d.local).map((d) => d.kind));
  const rows = await Promise.all(accounts.map((a) => decorate(a, localKinds.has(a.provider))));
  for (const v of logins) {
    const provider = providerOf(v) as string;
    // Sign-ins have no gateway priority: they are listed after the provider's accounts.
    const after = Math.max(0, ...accounts.filter((a) => a.provider === provider).map((a) => a.priority)) + 1;
    rows.push(subscriptionRow(v, provider, after));
  }
  return rows;
}

/** A saved sign-in has this id. When the vendor-app commands fail, no id is one. */
const isSubscription = async (id: string) => (await savedLogins().catch((): ExtAgentView[] => [])).some((v) => v.spec.id === id);

async function accountRow(id: string): Promise<DashAccount> {
  const row = (await listAccounts()).find((a) => a.id === id);
  if (!row) throw new Error(t("providerDashboard.adapter.notFound"));
  return row;
}

async function testConnection(id: string): Promise<ConnectionTestResult> {
  const fail = (e: unknown): ConnectionTestResult => {
    const err = toAppError(e);
    return { ok: false, billing: null, billing_note: null, sent_chat_request: null, models_found: null, latency_ms: null, failure_kind: err.providerKind, message: err.message };
  };
  if (await isSubscription(id)) {
    const view = await extAgentsApi.status(id);
    const ok = view.connection.state === "signed_in";
    return { ok, billing: "not_billed", billing_note: null, sent_chat_request: false, models_found: null, latency_ms: null, failure_kind: null, message: ok ? null : loginMessage(view.connection) };
  }
  const plan = await connectionApi.testPlan(id);
  // A billed chat test needs the owner's confirmation first; this screen has no such step, so nothing is sent.
  if (needsPaidConsent(plan)) {
    return { ok: false, billing: plan.billing, billing_note: plan.billing_note, sent_chat_request: false, models_found: null, latency_ms: null, failure_kind: null, message: t("providerDashboard.adapter.paidTestNotSent") };
  }
  try {
    const report = normalizeTestReport(await connectionApi.test(id));
    return { ok: true, billing: report.billing, billing_note: report.billing_note || null, sent_chat_request: report.sent_chat_request, models_found: null, latency_ms: report.latency_ms, failure_kind: null, message: report.label || null };
  } catch (e) {
    return { ...fail(e), billing: plan.billing, billing_note: plan.billing_note };
  }
}

export const providerDashboardApi: ProviderDashboardApi = {
  listProviders: async () => {
    const [catalog, views] = await Promise.all([descriptors(), extAgentsApi.list().catch((): ExtAgentView[] => [])]);
    return catalog.filter((d) => d.protocol !== "mock").map((d) => toProviderInfo(d, views));
  },
  listAccounts,
  addAccount: async (account) => {
    const created = await api.accountAdd(account);
    return accountRow(created.id);
  },
  addSubscription: async ({ agent_id, display_name }) => {
    const view = (await extAgentsApi.list()).find((v) => v.spec.id === agent_id);
    if (!view) throw new Error(t("providerDashboard.adapter.noVendorApp"));
    const name = display_name.trim() || view.spec.display_name;
    await extAgentsApi.save({ ...view.spec, display_name: name, auth: { ...view.spec.auth, mode: "vendor_login" } });
    return accountRow(agent_id);
  },
  updateAccount: async (id, patch) => {
    if (await isSubscription(id)) {
      const view = (await extAgentsApi.list()).find((v) => v.spec.id === id);
      if (view && patch.display_name !== undefined && patch.display_name.trim() !== view.spec.display_name) {
        await extAgentsApi.save({ ...view.spec, display_name: patch.display_name.trim() });
      }
      if (patch.enabled !== undefined) await extAgentsApi.setEnabled(id, patch.enabled);
      return accountRow(id);
    }
    await api.accountUpdate(id, patch);
    return accountRow(id);
  },
  removeAccount: async (id) => {
    const login = (await savedLogins().catch((): ExtAgentView[] => [])).find((v) => v.spec.id === id);
    // A further account is signed out first; the app's own one only leaves the list.
    if (login?.spec.account_of) await vendorSignInApi.removeAccount(id);
    else if (login) await extAgentsApi.remove(id);
    else await api.accountRemove(id);
  },
  testConnection,
  setPriority: async (updates) => {
    const subs = new Set((await savedLogins().catch((): ExtAgentView[] => [])).map((v) => v.spec.id));
    for (const u of updates) if (!subs.has(u.account_id)) await api.accountUpdate(u.account_id, { priority: u.priority });
  },
  setModelEnabled: async (accountId, modelId, enabled) => {
    const current = (await api.modelsList(accountId)).find((m) => m.info.model_id === modelId);
    if (!current) throw new Error(t("providerDashboard.adapter.modelNotFound", { model: modelId }));
    await api.modelSetOverrides(accountId, modelId, { ...current.overrides, disabled: !enabled });
  },
  setModelLimits: async (accountId, modelId, limits) => {
    const account = (await api.accountsList()).find((a) => a.id === accountId);
    if (!account) throw new Error(t("providerDashboard.adapter.notFound"));
    const key = { scope: { kind: "account", id: accountId, provider: account.provider }, model_id: modelId };
    await call<CatalogEntry>("catalog_set_settings", { key, patch: { max_tokens_per_request: limits.max_tokens_per_request } });
  },
  setSpendCap: async (accountId, monthlyLimitUsd) => {
    await api.accountUpdate(accountId, { monthly_limit_usd: monthlyLimitUsd });
  },
  // No command reports a balance or rate limits yet: say so rather than guess.
  getBalance: async () => ({ kind: "not_available" }),
  getRateLimits: async () => ({ source: "none", windows: [], observed_at: null, source_url: null }),
  startVendorLogin: async (agentId) => {
    await extAgentsApi.openLogin(agentId);
  },
  vendorLoginStatus: async (agentId) => {
    const view = await extAgentsApi.status(agentId);
    return { state: loginState(view.connection), checked_at: new Date().toISOString(), message: loginMessage(view.connection) };
  },
  listExternalAgents: async (): Promise<ExternalAgent[]> =>
    (await extAgentsApi.list())
      .filter((v) => providerOf(v) != null)
      .map((v) => ({
        agent_id: v.spec.id,
        provider: providerOf(v) as string,
        app_name: v.spec.display_name,
        installed: v.detection.installed,
        version: v.detection.version,
        login: loginState(v.connection),
        usage: v.usage ?? null,
      })),
};
