import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { groupOf, loginState, monthStart, providerDashboardApi, setupOf, toProviderInfo, vendorLoginOf, type ExtAgentView } from "./api-provider-dashboard";

const health = { status: "healthy", last_success_at: null, last_error_at: null, last_error_kind: null, last_error: null, consecutive_failures: 0, unavailable_until: null };
const ACCOUNT = { id: "a1", provider: "groq", display_name: "Groq key", auth_method: "api_key", base_url: null, has_secret: true, account_group: null, priority: 3, enabled: true, monthly_limit_usd: 10, default_model: null, health, created_at: "t", updated_at: "t" };
const GROQ = { kind: "groq", name: "Groq", protocol: "open_ai_chat", default_base_url: "https://api.groq.com/openai/v1", requires_api_key: true, local: false, notes: "", regions: [], base_url_template: null, key_test: { method: "models_list" }, plans_not_to_use: null, adapter_ready: true };
const OLLAMA = { ...GROQ, kind: "ollama", name: "Ollama", default_base_url: "http://localhost:11434", requires_api_key: false, local: true };
const MODEL = { account_id: "a1", info: { model_id: "llama", display_name: "Llama", context_window: null, max_output_tokens: 8192, capabilities: {}, pricing: null, size_bytes: null, details: null }, overrides: { display_name: null, context_window: null, capabilities: null, pricing: null, disabled: true, strengths: ["x"], tier: 2 }, available: true };

function view(id: string, over: Partial<ExtAgentView> = {}): ExtAgentView {
  return {
    spec: { id, display_name: id === "claude-code" ? "Claude Code" : id, executable: "x", args: [], auth: { mode: "vendor_login", vendor_login: { status: "allowed" }, api_key: { status: "allowed" }, terms_source: "terms", login: null }, run_style: "headless", sandbox_notes: "" },
    saved: false,
    enabled: false,
    detection: { installed: true, version: "1.0" },
    connection: { state: "signed_in" },
    ...over,
  };
}

/** Answers by command name. */
function backend(answers: Record<string, unknown>) {
  invoke.mockImplementation(async (cmd: string) => {
    if (!(cmd in answers)) throw new Error(`unexpected ${cmd}`);
    const a = answers[cmd];
    return typeof a === "function" ? (a as () => unknown)() : a;
  });
}

describe("provider dashboard adapter: providers", () => {
  it("groups and sets up providers without inventing billing facts", () => {
    expect(groupOf({ kind: "open_router", local: false })).toBe("aggregator");
    expect(groupOf({ kind: "ollama", local: true })).toBe("local");
    expect(groupOf({ kind: "anthropic", local: false })).toBe("cloud");
    expect(setupOf({ ...GROQ, kind: "azure_foundry", default_base_url: null } as never).base_url).toBe("required");
    expect(setupOf({ ...GROQ, kind: "cloudflare_workers_ai", default_base_url: null, base_url_template: "https://x/{account_id}/v1" } as never).cloudflare_account_id).toBe("required");
    const info = toProviderInfo(GROQ as never, []);
    expect(info.billing).toEqual([]);
    expect(info.balance_api).toBe(false);
    expect(info.test_billing).toBe("unknown");
    expect(info.connection_kinds).toEqual(["api_key"]);
    expect(toProviderInfo(OLLAMA as never, []).test_billing).toBe("not_billed");
  });

  it("offers a sign-in only through a vendor-login spec, disabled with the reason when not allowed", () => {
    expect(vendorLoginOf("anthropic", [view("claude-code")])).toMatchObject({ agent_id: "claude-code", allowed: true });
    const refused = view("claude-code");
    refused.spec.auth.vendor_login = { status: "not_allowed", reason: "terms" };
    expect(vendorLoginOf("anthropic", [refused])).toMatchObject({ allowed: false, not_allowed_reason: "terms" });
    expect(vendorLoginOf("groq", [view("claude-code")])).toBeNull();
    expect(toProviderInfo({ ...GROQ, kind: "anthropic" } as never, [view("claude-code")]).connection_kinds).toEqual(["api_key", "subscription"]);
  });

  it("maps vendor app states", () => {
    expect(loginState({ state: "cli_missing", looked_for: "claude" })).toBe("app_not_installed");
    expect(loginState({ state: "not_allowed_by_vendor_terms", mode: "vendor_login", reason: "r" })).toBe("not_allowed");
    expect(loginState({ state: "visible_terminal_only" })).toBe("unknown");
    expect(loginState({ state: "signed_in" })).toBe("signed_in");
  });

  it("counts spend from the start of the UTC month", () => {
    expect(monthStart(new Date("2026-12-18T10:00:00Z"))).toBe("2026-12-01T00:00:00.000Z");
  });
});

describe("provider dashboard adapter: accounts", () => {
  beforeEach(() => {
    invoke.mockReset();
  });

  it("joins accounts with models, catalogue caps, spend and saved sign-ins", async () => {
    backend({
      accounts_list: [ACCOUNT],
      provider_catalog: [GROQ, OLLAMA],
      ext_agents_list: [view("claude-code", { saved: true, enabled: true }), view("antigravity")],
      models_list: [MODEL],
      catalog_search: { items: [{ model_id: "llama", settings: { max_tokens_per_request: 1000 } }], total: 1, limit: 200, offset: 0, has_more: false },
      usage_summary: { known_cost_usd: 1.25 },
    });
    const rows = await providerDashboardApi.listAccounts();
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ id: "a1", connection: "api_key", month_spend_usd: 1.25 });
    expect(rows[0]?.models[0]).toEqual({ model_id: "llama", display_name: "Llama", available: true, enabled: false, max_tokens_per_request: 1000, provider_max_output_tokens: 8192 });
    expect(rows[1]).toMatchObject({ id: "claude-code", provider: "anthropic", connection: "subscription", auth_method: "none", monthly_limit_usd: null, models: [] });
    expect(invoke).toHaveBeenCalledWith("usage_summary", { since: expect.stringMatching(/-01T00:00:00\.000Z$/), accountId: "a1" });
  });

  it("changes only `disabled` when a model is switched on or off", async () => {
    backend({ models_list: [MODEL], model_set_overrides: null });
    await providerDashboardApi.setModelEnabled("a1", "llama", true);
    expect(invoke).toHaveBeenLastCalledWith("model_set_overrides", { accountId: "a1", modelId: "llama", overrides: { ...MODEL.overrides, disabled: false } });
  });

  it("stores a model's token cap in the catalogue", async () => {
    backend({ accounts_list: [ACCOUNT], catalog_set_settings: {} });
    await providerDashboardApi.setModelLimits("a1", "llama", { max_tokens_per_request: null });
    expect(invoke).toHaveBeenLastCalledWith("catalog_set_settings", { key: { scope: { kind: "account", id: "a1", provider: "groq" }, model_id: "llama" }, patch: { max_tokens_per_request: null } });
  });

  it("treats every id as a gateway account while the vendor-app commands are not connected", async () => {
    backend({ ext_agents_list: () => Promise.reject({ code: "not_connected", message: "not connected", provider_kind: null, retry_after_secs: null }), account_remove: null, provider_catalog: [{ ...GROQ, kind: "anthropic" }] });
    await providerDashboardApi.removeAccount("a1");
    expect(invoke).toHaveBeenLastCalledWith("account_remove", { id: "a1" });
    const [anthropic] = await providerDashboardApi.listProviders();
    expect(anthropic?.vendor_login).toBeNull();
    expect(anthropic?.connection_kinds).toEqual(["api_key"]);
  });

  it("never sets a gateway priority on a sign-in", async () => {
    backend({ ext_agents_list: [view("claude-code", { saved: true })], account_update: ACCOUNT });
    await providerDashboardApi.setPriority([{ account_id: "claude-code", priority: 1 }, { account_id: "a1", priority: 2 }]);
    const updates = invoke.mock.calls.filter((c) => c[0] === "account_update");
    expect(updates).toEqual([["account_update", { id: "a1", patch: { priority: 2 } }]]);
  });

  it("does not send a billed test from this screen", async () => {
    backend({ ext_agents_list: [], connection_test_plan: { method: { method: "minimal_chat" }, label: "l", billing: "billed", billing_note: "n", sends_chat_request: true } });
    const r = await providerDashboardApi.testConnection("a1");
    expect(r.ok).toBe(false);
    expect(r.sent_chat_request).toBe(false);
    expect(r.billing).toBe("billed");
    expect(invoke.mock.calls.some((c) => c[0] === "test_connection")).toBe(false);
  });

  it("runs an unbilled test and reports a failure with its kind", async () => {
    const plan = { method: { method: "models_list" }, label: "l", billing: "unknown", billing_note: "n", sends_chat_request: false };
    backend({ ext_agents_list: [], connection_test_plan: plan, test_connection: { account_id: "a1", method: plan.method, label: "Model list", billing: "unknown", billing_note: "n", sent_chat_request: false, latency_ms: 12 } });
    expect(await providerDashboardApi.testConnection("a1")).toMatchObject({ ok: true, latency_ms: 12, sent_chat_request: false, billing: "unknown" });
    backend({
      ext_agents_list: [],
      connection_test_plan: plan,
      test_connection: () => Promise.reject({ code: "provider", message: "bad key", provider_kind: "auth", retry_after_secs: null }),
    });
    expect(await providerDashboardApi.testConnection("a1")).toMatchObject({ ok: false, failure_kind: "auth", message: "bad key" });
  });

  it("says balance and rate limits are not available rather than guessing", async () => {
    expect(await providerDashboardApi.getBalance("a1")).toEqual({ kind: "not_available" });
    expect(await providerDashboardApi.getRateLimits("a1")).toMatchObject({ source: "none", windows: [] });
  });
});
