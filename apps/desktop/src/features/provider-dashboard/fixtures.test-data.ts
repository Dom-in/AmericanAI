/** Test fixtures only. Never imported by the dashboard itself. Billing texts are invented for tests. */
import type { AccountHealth, ProviderAccount, ProviderDashboardApi, ProviderInfo, SetupFields } from "./types";

export const NOW = new Date(2026, 11, 18, 14, 0, 0);
const at = (minutes: number) => new Date(NOW.getTime() + minutes * 60_000).toISOString();

const KEY_ONLY: SetupFields = { api_key: "required", base_url: "hidden", regions: [], region_label: null, azure_deployments: "hidden", cloudflare_account_id: "hidden", api_key_page_url: "https://example.test/keys" };

export const ANTHROPIC: ProviderInfo = {
  kind: "anthropic",
  name: "Anthropic",
  protocol: "anthropic_messages",
  default_base_url: "https://api.anthropic.com",
  requires_api_key: true,
  local: false,
  notes: "Claude API. A Claude.ai consumer subscription does not include API access; use a Console API key.",
  base_url_template: null,
  adapter_ready: true,
  plans_not_to_use: null,
  group: "cloud",
  status_page_url: "https://status.example.test/anthropic",
  setup: KEY_ONLY,
  test_billing: "unknown",
  balance_api: false,
  billing: [{ kind: "pay_as_you_go", text: "Prepaid credits, billed per token", may_end: false, source_url: "https://example.test/pricing", checked_on: "2026-12-18" }],
  connection_kinds: ["api_key", "subscription"],
  vendor_login: { agent_id: "claude-code", app_name: "Claude Code", allowed: true, not_allowed_reason: null, terms_source: "https://example.test/terms" },
};

export const GROQ: ProviderInfo = {
  ...ANTHROPIC,
  kind: "groq",
  name: "Groq",
  protocol: "open_ai_chat",
  default_base_url: "https://api.groq.com/openai/v1",
  notes: "GroqCloud API key.",
  status_page_url: "https://groqstatus.example.test",
  test_billing: "billed",
  connection_kinds: ["api_key"],
  vendor_login: null,
  billing: [{ kind: "free_tier", text: "50 requests/day", may_end: true, source_url: "https://example.test/groq-billing", checked_on: "2026-12-18" }],
};

export const AZURE: ProviderInfo = {
  ...ANTHROPIC,
  kind: "azure_foundry",
  name: "Azure AI Foundry",
  protocol: "open_ai_chat",
  default_base_url: null,
  notes: "Per-resource endpoint. A Microsoft 365 Copilot plan does not include API access.",
  status_page_url: null,
  setup: { ...KEY_ONLY, base_url: "required", azure_deployments: "required" },
  test_billing: "unknown",
  billing: [],
  connection_kinds: ["api_key"],
  vendor_login: null,
};

export const CLOUDFLARE: ProviderInfo = {
  ...ANTHROPIC,
  kind: "cloudflare_workers_ai",
  name: "Cloudflare Workers AI",
  protocol: "open_ai_chat",
  default_base_url: null,
  notes: "Account-specific URLs.",
  base_url_template: "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1",
  group: "aggregator",
  setup: { ...KEY_ONLY, cloudflare_account_id: "required" },
  billing: [],
  connection_kinds: ["api_key"],
  vendor_login: null,
};

export const OPENROUTER: ProviderInfo = {
  ...ANTHROPIC,
  kind: "open_router",
  name: "OpenRouter",
  protocol: "open_ai_chat",
  default_base_url: "https://openrouter.ai/api/v1",
  notes: "One key for many model makers.",
  group: "aggregator",
  balance_api: true,
  billing: [],
  connection_kinds: ["api_key"],
  vendor_login: null,
};

export const ALIBABA: ProviderInfo = {
  ...ANTHROPIC,
  kind: "alibaba_model_studio",
  name: "Alibaba Cloud Model Studio",
  notes: "Model Studio API key. The Coding Plan cannot be used with this app.",
  default_base_url: null,
  setup: {
    ...KEY_ONLY,
    regions: [
      { id: "intl", label: "International (Singapore)", base_url: "https://intl.example.test/v1" },
      { id: "cn", label: "China (Beijing)", base_url: "https://cn.example.test/v1" },
    ],
    region_label: "Site",
  },
  connection_kinds: ["api_key"],
  vendor_login: { agent_id: "qwen-code", app_name: "Qwen Code", allowed: false, not_allowed_reason: "The Coding Plan may only be used in the vendor's listed coding tools.", terms_source: "https://example.test/coding-plan" },
};

export const OLLAMA: ProviderInfo = {
  ...ANTHROPIC,
  kind: "ollama",
  name: "Ollama",
  protocol: "ollama",
  default_base_url: "http://localhost:11434",
  requires_api_key: false,
  local: true,
  notes: "Local runtime.",
  group: "local",
  status_page_url: null,
  setup: { ...KEY_ONLY, api_key: "hidden", base_url: "optional", api_key_page_url: null },
  test_billing: "not_billed",
  connection_kinds: ["local"],
  vendor_login: null,
  billing: [{ kind: "local", text: "Runs on your own hardware", may_end: false, source_url: "https://example.test/ollama", checked_on: "2026-12-01" }],
};

export const PROVIDERS = [ANTHROPIC, GROQ, AZURE, CLOUDFLARE, OPENROUTER, ALIBABA, OLLAMA];

const HEALTHY: AccountHealth = { status: "healthy", last_success_at: at(-5), last_error_at: null, last_error_kind: null, last_error: null, consecutive_failures: 0, unavailable_until: null };

export const account = (id: string, over: Partial<ProviderAccount> = {}): ProviderAccount => ({
  id,
  provider: "anthropic",
  display_name: id,
  auth_method: "api_key",
  base_url: null,
  has_secret: true,
  account_group: null,
  priority: 100,
  enabled: true,
  monthly_limit_usd: null,
  default_model: null,
  health: HEALTHY,
  connection: "api_key",
  created_at: at(-10_000),
  updated_at: at(-100),
  month_spend_usd: null,
  models: [],
  ...over,
});

export const RATE_LIMITED: AccountHealth = { ...HEALTHY, status: "degraded", last_error_at: at(-1), last_error_kind: "rate_limited", last_error: "rate limited", consecutive_failures: 2, unavailable_until: new Date(2026, 11, 18, 14, 5).toISOString() };
export const OUT_OF_CREDITS: AccountHealth = { ...HEALTHY, status: "unavailable", last_error_at: at(-2), last_error_kind: "quota_exhausted", last_error: "credit balance too low", consecutive_failures: 1 };
export const BAD_KEY: AccountHealth = { ...HEALTHY, status: "unavailable", last_error_kind: "auth", last_error: "invalid x-api-key" };
export const DOWN: AccountHealth = { ...HEALTHY, status: "unavailable", last_error_kind: "server", last_error: "503" };

export const ACCOUNTS: ProviderAccount[] = [
  account("work", {
    display_name: "Work key",
    priority: 10,
    monthly_limit_usd: 50,
    month_spend_usd: 40,
    models: [
      { model_id: "big-1", display_name: "Big One", available: true, enabled: true, max_tokens_per_request: 4000, provider_max_output_tokens: 64000 },
      { model_id: "small-1", display_name: "Small One", available: false, enabled: false, max_tokens_per_request: null, provider_max_output_tokens: null },
    ],
  }),
  account("personal", { display_name: "Personal key", priority: 20, health: RATE_LIMITED }),
  account("router", { provider: "open_router", display_name: "Router", priority: 30, health: OUT_OF_CREDITS }),
  account("laptop", { provider: "ollama", display_name: "This PC", auth_method: "none", has_secret: false, priority: 40, connection: "local" }),
  account("plan", { display_name: "My Pro plan", auth_method: "none", has_secret: false, priority: 50, connection: "subscription" }),
];

/** An adapter whose calls never settle, for rendering tests. */
export const pendingApi: ProviderDashboardApi = {
  listProviders: () => new Promise(() => {}),
  listAccounts: () => new Promise(() => {}),
  addAccount: () => new Promise(() => {}),
  addSubscription: () => new Promise(() => {}),
  updateAccount: () => new Promise(() => {}),
  removeAccount: () => new Promise(() => {}),
  testConnection: () => new Promise(() => {}),
  setPriority: () => new Promise(() => {}),
  setModelEnabled: () => new Promise(() => {}),
  setModelLimits: () => new Promise(() => {}),
  setSpendCap: () => new Promise(() => {}),
  getBalance: () => new Promise(() => {}),
  getRateLimits: () => new Promise(() => {}),
  startVendorLogin: () => new Promise(() => {}),
  vendorLoginStatus: () => new Promise(() => {}),
  listExternalAgents: () => new Promise(() => {}),
};
