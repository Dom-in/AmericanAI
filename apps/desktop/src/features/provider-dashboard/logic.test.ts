import { describe, expect, it } from "vitest";
import { ACCOUNTS, ALIBABA, ANTHROPIC, AZURE, BAD_KEY, CLOUDFLARE, DOWN, GROQ, NOW, OLLAMA, OPENROUTER, OUT_OF_CREDITS, PROVIDERS, RATE_LIMITED, account } from "./fixtures.test-data";
import {
  BALANCE_NOT_AVAILABLE,
  accountHealth,
  accountsFor,
  balanceText,
  buildNewAccount,
  buildNewSubscription,
  buildPatch,
  cloudflareIdOf,
  connectionOptions,
  defaultConnection,
  describeBillingClaim,
  emptyForm,
  formatCheckedOn,
  groupProviders,
  modelLimitText,
  moveItem,
  movedText,
  parseMaxTokens,
  parseSpendCap,
  providerStatus,
  rateLimitRows,
  regionOf,
  reorderPriorities,
  spendCapView,
  subscriptionBanner,
  subscriptionWarning,
  testCostNote,
  testResultText,
  validateAccountForm,
  vendorLoginText,
} from "./logic";

describe("grouping and search", () => {
  it("groups as Cloud, Aggregators, Local, connected providers first", () => {
    const sections = groupProviders(PROVIDERS, ACCOUNTS, "");
    expect(sections.map((s) => s.group)).toEqual(["cloud", "aggregator", "local"]);
    expect(sections[0]?.providers.map((p) => p.name)).toEqual(["Anthropic", "Alibaba Cloud Model Studio", "Azure AI Foundry", "Groq"]);
    expect(sections[1]?.providers.map((p) => p.name)).toEqual(["OpenRouter", "Cloudflare Workers AI"]);
  });

  it("searches names, kinds, notes and account names, and drops empty groups", () => {
    expect(groupProviders(PROVIDERS, ACCOUNTS, "olla").map((s) => s.group)).toEqual(["local"]);
    expect(groupProviders(PROVIDERS, ACCOUNTS, "open router")[0]?.providers.map((p) => p.kind)).toEqual(["open_router"]);
    expect(groupProviders(PROVIDERS, ACCOUNTS, "personal key")[0]?.providers.map((p) => p.kind)).toEqual(["anthropic"]);
    expect(groupProviders(PROVIDERS, ACCOUNTS, "nothing like this")).toEqual([]);
  });

  it("orders a provider's accounts by priority then name", () => {
    const list = [account("b", { priority: 5 }), account("a", { priority: 5 }), account("c", { priority: 1 }), account("x", { provider: "groq" })];
    expect(accountsFor("anthropic", list).map((a) => a.id)).toEqual(["c", "a", "b"]);
  });
});

describe("health", () => {
  it("says rate limited until a clock time", () => {
    const h = accountHealth(account("a", { health: RATE_LIMITED }), NOW);
    expect(h.state).toBe("rate_limited");
    expect(h.label).toBe("Rate limited until 14:05");
    expect(h.detail).toContain("in 5 min");
  });

  it("maps failure kinds to plain states", () => {
    expect(accountHealth(account("a", { health: OUT_OF_CREDITS }), NOW).label).toBe("Out of credits");
    expect(accountHealth(account("a", { health: BAD_KEY }), NOW).label).toBe("Sign-in problem");
    expect(accountHealth(account("a", { health: DOWN }), NOW).label).toBe("AI service is down");
    expect(accountHealth(account("a"), NOW).label).toBe("OK");
    expect(accountHealth(account("a", { enabled: false, health: BAD_KEY }), NOW).label).toBe("Disabled");
    expect(accountHealth(account("a", { health: { ...BAD_KEY, status: "unknown", last_error_kind: null } }), NOW).label).toBe("Not checked yet");
  });

  it("ignores an old failure once the account is healthy again", () => {
    expect(accountHealth(account("a", { health: { ...OUT_OF_CREDITS, status: "healthy" } }), NOW).state).toBe("ok");
  });

  it("summarises a provider from its enabled accounts", () => {
    expect(providerStatus([], NOW).label).toBe("Not connected");
    expect(providerStatus([account("a", { enabled: false })], NOW).label).toBe("All accounts disabled");
    expect(providerStatus([account("a")], NOW)).toEqual({ label: "Connected", tone: "ok" });
    expect(providerStatus([account("a"), account("b", { health: RATE_LIMITED })], NOW).label).toBe("Connected, needs attention");
    expect(providerStatus([account("a", { health: BAD_KEY })], NOW)).toEqual({ label: "Not working", tone: "danger" });
  });
});

describe("warnings and billing", () => {
  it("finds subscription and plan warnings in the descriptor note", () => {
    expect(subscriptionWarning(ANTHROPIC.notes)).toBe("A Claude.ai consumer subscription does not include API access; use a Console API key.");
    expect(subscriptionWarning(ALIBABA.notes)).toBe("The Coding Plan cannot be used with this app.");
    expect(subscriptionWarning(AZURE.notes)).toContain("Copilot plan does not include API access");
    expect(subscriptionWarning(GROQ.notes)).toBeNull();
    expect(subscriptionWarning("Pay-as-you-go plans available.")).toBeNull();
  });

  it("points to sign-in from the banner only where the vendor allows it", () => {
    expect(subscriptionBanner(ANTHROPIC)).toContain('add a "Sign in with your account" connection, which goes through Claude Code');
    expect(subscriptionBanner(ALIBABA)).toBe("The Coding Plan cannot be used with this app.");
    expect(subscriptionBanner(GROQ)).toBeNull();
  });

  it("states billing only in the provider's words, with the may-end flag", () => {
    expect(describeBillingClaim(GROQ.billing[0]!)).toBe("Free tier: 50 requests/day, a promotion that can end.");
    expect(describeBillingClaim(ANTHROPIC.billing[0]!)).toBe("Pay as you go: Prepaid credits, billed per token.");
    expect(formatCheckedOn("2026-12-18")).toBe("18 Dec 2026");
    expect(formatCheckedOn("soon")).toBe("soon");
  });

  it("spells out when a connection test costs money", () => {
    expect(testCostNote("billed")).toEqual({ text: "This sends a small paid request", costs: true });
    expect(testCostNote("not_billed")).toEqual({ text: "No charge (runs on this PC)", costs: false });
    expect(testCostNote("unknown")).toEqual({ text: "This AI service may or may not charge for it", costs: true });
    for (const b of ["billed", "not_billed", "unknown"] as const) expect(testCostNote(b).text.toLowerCase()).not.toContain("free");
    expect(testCostNote("unknown", "subscription", "Claude Code").text).toBe("This sends a 1-token request through Claude Code. It counts towards your plan's usage limits.");
  });
});

describe("connection kinds", () => {
  it("offers key and sign-in where the vendor's app allows it", () => {
    expect(connectionOptions(ANTHROPIC)).toEqual([
      { kind: "api_key", label: "API key", disabled: false, reason: null },
      { kind: "subscription", label: "Sign in with your account", disabled: false, reason: null },
    ]);
    expect(defaultConnection(ANTHROPIC)).toBe("api_key");
  });

  it("lists a forbidden sign-in as disabled, with the reason", () => {
    const opts = connectionOptions(ALIBABA);
    expect(opts.map((o) => o.kind)).toEqual(["api_key", "subscription"]);
    expect(opts[1]).toMatchObject({ disabled: true, reason: "Not allowed by Alibaba Cloud Model Studio's terms. The Coding Plan may only be used in the vendor's listed coding tools." });
  });

  it("offers only what the vendor supports", () => {
    expect(connectionOptions(GROQ).map((o) => o.kind)).toEqual(["api_key"]);
    expect(connectionOptions(OLLAMA).map((o) => o.kind)).toEqual(["local"]);
    expect(defaultConnection(OLLAMA)).toBe("local");
  });

  it("promises the vendor's own sign-in", () => {
    expect(vendorLoginText(ANTHROPIC)).toBe("Uses Anthropic's own app (Claude Code); you sign in on Anthropic's website; AmericanAI never sees your password or login token.");
  });

  it("needs no key, address or cap for a sign-in connection", () => {
    const form = { ...emptyForm(ANTHROPIC, null), connection: "subscription" as const, displayName: "My plan", monthlyLimit: "nonsense" };
    expect(validateAccountForm(form, ANTHROPIC, { account: null, keyEntered: false })).toEqual({});
    expect(buildNewSubscription(form, ANTHROPIC)).toEqual({ provider: "anthropic", agent_id: "claude-code", display_name: "My plan" });
    expect(buildNewSubscription(form, GROQ)).toBeNull();
  });

  it("refuses a sign-in the vendor does not allow", () => {
    const form = { ...emptyForm(ALIBABA, null), connection: "subscription" as const, displayName: "Plan" };
    expect(validateAccountForm(form, ALIBABA, { account: null, keyEntered: false }).connection).toContain("Not allowed");
  });

  it("says a subscription is not billed per token", () => {
    expect(spendCapView({ monthly_limit_usd: 5, month_spend_usd: 1, connection: "subscription" }).text).toContain("Billed by your subscription");
  });
});

describe("credits and limits", () => {
  it("shows a balance only where the provider has an API for it", () => {
    expect(balanceText(ANTHROPIC, null)).toBe(BALANCE_NOT_AVAILABLE);
    expect(balanceText(OPENROUTER, { kind: "not_available" })).toBe(BALANCE_NOT_AVAILABLE);
    expect(balanceText(OPENROUTER, null)).toBe("Checking");
    expect(balanceText(OPENROUTER, { kind: "balance", remaining: 12.5, currency: "USD", fetched_at: NOW.toISOString() })).toBe("$12.50 left");
    expect(balanceText(OPENROUTER, { kind: "balance", remaining: 1200, currency: "credits", fetched_at: NOW.toISOString() })).toBe("1,200 credits left");
  });

  it("lists known rate limits and nothing when none are published", () => {
    expect(rateLimitRows(null)).toEqual([]);
    expect(rateLimitRows({ source: "none", windows: [], observed_at: null, source_url: null })).toEqual([]);
    const rows = rateLimitRows(
      {
        source: "response_headers",
        observed_at: NOW.toISOString(),
        source_url: null,
        windows: [
          { label: "Requests per day", limit: 1000, remaining: 950, resets_at: new Date(NOW.getTime() + 3 * 3600_000).toISOString() },
          { label: "Tokens per minute", limit: 6000, remaining: null, resets_at: null },
          { label: "Unknown", limit: null, remaining: null, resets_at: null },
        ],
      },
      NOW,
    );
    expect(rows).toEqual([
      { label: "Requests per day", value: "950 of 1,000 left, resets in 3 h" },
      { label: "Tokens per minute", value: "6,000" },
    ]);
  });

  it("parses spending caps", () => {
    expect(parseSpendCap("")).toBeNull();
    expect(parseSpendCap("$1,250.50")).toBe(1250.5);
    expect(parseSpendCap("-3")).toBe("invalid");
    expect(parseSpendCap("ten")).toBe("invalid");
  });

  it("colours the cap by what is left", () => {
    expect(spendCapView({ monthly_limit_usd: 50, month_spend_usd: 10 }).tone).toBe("ok");
    expect(spendCapView({ monthly_limit_usd: 50, month_spend_usd: 40 })).toEqual({ text: "$40.00 of $50.00 this month", used: 0.8, tone: "warn" });
    expect(spendCapView({ monthly_limit_usd: 50, month_spend_usd: 49 }).tone).toBe("danger");
    expect(spendCapView({ monthly_limit_usd: null, month_spend_usd: null }).text).toBe("No cap");
    expect(spendCapView({ monthly_limit_usd: 5, month_spend_usd: null }).used).toBeNull();
  });

  it("validates per-model token limits against the provider's own", () => {
    expect(parseMaxTokens("", 100)).toEqual({ value: null });
    expect(parseMaxTokens("4,000", 64000)).toEqual({ value: 4000 });
    expect(parseMaxTokens("0", null)).toHaveProperty("error");
    expect(parseMaxTokens("1.5", null)).toHaveProperty("error");
    expect(parseMaxTokens("70000", 64000)).toEqual({ error: "The AI service allows at most 64,000 tokens for this model." });
    expect(modelLimitText(ACCOUNTS[0]!.models[0]!)).toBe("Max 4,000 tokens per request");
    expect(modelLimitText(ACCOUNTS[0]!.models[1]!)).toBe("No limit set");
  });
});

describe("priority", () => {
  it("moves items", () => {
    expect(moveItem([1, 2, 3], 0, 2)).toEqual([2, 3, 1]);
    expect(moveItem([1, 2, 3], 2, 0)).toEqual([3, 1, 2]);
    expect(moveItem([1, 2, 3], 5, 0)).toEqual([1, 2, 3]);
  });

  it("reuses the accounts' own priority slots and returns only changes", () => {
    const list = [account("a", { priority: 10 }), account("b", { priority: 20 }), account("c", { priority: 30 })];
    expect(reorderPriorities(list, 2, 0)).toEqual([
      { account_id: "c", priority: 10 },
      { account_id: "a", priority: 20 },
      { account_id: "b", priority: 30 },
    ]);
    expect(reorderPriorities(list, 0, 1)).toEqual([
      { account_id: "b", priority: 10 },
      { account_id: "a", priority: 20 },
    ]);
    expect(reorderPriorities(list, 1, 1)).toEqual([]);
  });

  it("spreads out equal priorities so the order sticks", () => {
    const list = [account("a", { priority: 100 }), account("b", { priority: 100 })];
    // b keeps 100 and stays first only because a moves to 101.
    expect(reorderPriorities(list, 1, 0)).toEqual([{ account_id: "a", priority: 101 }]);
  });
});

describe("account form", () => {
  const filled = (provider = ANTHROPIC) => ({ ...emptyForm(provider, null), displayName: "Work" });

  it("needs a name and, for a new account, a key", () => {
    const e = validateAccountForm(emptyForm(ANTHROPIC, null), ANTHROPIC, { account: null, keyEntered: false });
    expect(e.displayName).toBeDefined();
    expect(e.apiKey).toBe("Anthropic needs an API key.");
    expect(validateAccountForm(filled(), ANTHROPIC, { account: null, keyEntered: true })).toEqual({});
    expect(validateAccountForm(filled(), ANTHROPIC, { account: ACCOUNTS[0]!, keyEntered: false })).toEqual({});
  });

  it("asks for provider-specific fields", () => {
    const az = validateAccountForm(filled(AZURE), AZURE, { account: null, keyEntered: true });
    expect(az.baseUrl).toBeDefined();
    const cf = validateAccountForm({ ...filled(CLOUDFLARE), cloudflareAccountId: "abc" }, CLOUDFLARE, { account: null, keyEntered: true });
    expect(cf.cloudflareAccountId).toContain("32");
    expect(validateAccountForm({ ...filled(ALIBABA), region: "mars" }, ALIBABA, { account: null, keyEntered: true }).region).toBe("Choose a site.");
    expect(emptyForm(ALIBABA, null).region).toBe("intl");
    expect(validateAccountForm({ ...filled(OLLAMA), baseUrl: "localhost" }, OLLAMA, { account: null, keyEntered: false }).baseUrl).toBeDefined();
    expect(validateAccountForm({ ...filled(), monthlyLimit: "lots" }, ANTHROPIC, { account: null, keyEntered: true }).monthlyLimit).toBeDefined();
  });

  it("asks for the key again when a saved key would move to another server", () => {
    const local = { ...OLLAMA, setup: { ...OLLAMA.setup, api_key: "optional" as const } };
    const acc = account("o", { provider: "ollama", base_url: null, has_secret: true, connection: "local" });
    const form = { ...emptyForm(local, acc), baseUrl: "http://other:11434" };
    expect(validateAccountForm(form, local, { account: acc, keyEntered: false }).apiKey).toContain("never sent to a new address");
  });

  it("builds a new account with exactly the gateway's fields", () => {
    const form = { ...filled(AZURE), baseUrl: " https://r.example.test/ ", monthlyLimit: "25", cloudflareAccountId: "ignored" };
    const n = buildNewAccount(form, AZURE, "  sk-123  ");
    expect(n).toEqual({ provider: "azure_foundry", display_name: "Work", base_url: "https://r.example.test/", api_key: "sk-123", account_group: null, priority: null, monthly_limit_usd: 25 });
    expect(buildNewAccount(filled(OLLAMA), OLLAMA, "should not be sent").api_key).toBeNull();
  });

  it("saves a region and a Cloudflare account id as the address", () => {
    const site = buildNewAccount({ ...filled(ALIBABA), region: "cn" }, ALIBABA, "k");
    expect(site.base_url).toBe("https://cn.example.test/v1");
    expect(regionOf(ALIBABA, site.base_url)).toBe("cn");
    expect(emptyForm(ALIBABA, account("a", { provider: "alibaba_model_studio", base_url: "https://cn.example.test/v1" })).region).toBe("cn");
    const id = "0123456789abcdef0123456789abcdef";
    const cf = buildNewAccount({ ...filled(CLOUDFLARE), cloudflareAccountId: id }, CLOUDFLARE, "k");
    expect(cf.base_url).toBe(`https://api.cloudflare.com/client/v4/accounts/${id}/ai/v1`);
    expect(cloudflareIdOf(CLOUDFLARE, cf.base_url)).toBe(id);
    expect(cloudflareIdOf(CLOUDFLARE, "https://elsewhere.example.test/v1")).toBeNull();
  });

  it("patches only what changed, and a key only when one was typed", () => {
    const acc = ACCOUNTS[0]!;
    const form = emptyForm(ANTHROPIC, acc);
    expect(buildPatch(form, ANTHROPIC, acc, null)).toEqual({});
    expect(buildPatch({ ...form, displayName: "Renamed", monthlyLimit: "" }, ANTHROPIC, acc, "")).toEqual({ display_name: "Renamed", monthly_limit_usd: null });
    expect(buildPatch(form, ANTHROPIC, acc, "new-key")).toEqual({ api_key: "new-key" });
    const plan = ACCOUNTS.find((a) => a.connection === "subscription")!;
    expect(buildPatch({ ...emptyForm(ANTHROPIC, plan), displayName: "Max plan", monthlyLimit: "9" }, ANTHROPIC, plan, "x")).toEqual({ display_name: "Max plan" });
  });
});

describe("announcements", () => {
  it("says where a moved connection is now", () => {
    expect(movedText("Work key", 0, 3)).toBe("Work key moved to position 1 of 3.");
  });

  it("words the connection test result", () => {
    expect(testResultText({ ok: true, billing: "unknown", billing_note: null, sent_chat_request: false, models_found: 1, latency_ms: null, failure_kind: null, message: null })).toBe("Connected, 1 model found.");
    expect(testResultText({ ok: true, billing: "unknown", billing_note: null, sent_chat_request: false, models_found: null, latency_ms: null, failure_kind: null, message: null })).toBe("Connected.");
    expect(testResultText({ ok: false, billing: null, billing_note: null, sent_chat_request: null, models_found: null, latency_ms: null, failure_kind: null, message: "bad key" })).toBe("Failed: bad key");
    expect(testResultText({ ok: false, billing: null, billing_note: null, sent_chat_request: null, models_found: null, latency_ms: null, failure_kind: null, message: null })).toBe("Failed.");
  });
});
