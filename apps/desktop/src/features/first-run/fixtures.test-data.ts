/** Records as the backend sends them, for the guided start's tests. */
import type { LocalProbe, ProviderAccount, ProviderDescriptor } from "@/lib/api";
import type { ChatGptPlanAccount } from "@/lib/api-chatgpt";
import type { StartCost, StartModel } from "@/lib/api-simple-start";
import type { VendorSignInView } from "@/lib/api-vendor-sign-in";
import { modelOption, type StartOption } from "./flow";

export const model = (id: string, account: string, cost: StartCost = "metered"): StartModel => ({
  account_id: account,
  account_name: `Account ${account}`,
  provider: cost === "test_only" ? "mock" : "open_ai",
  provider_name: "Provider",
  model_id: id,
  display_name: `Model ${id}`,
  cost,
});

export const option = (...a: Parameters<typeof model>): StartOption => modelOption(model(...a));

export const signIn = (patch: Partial<VendorSignInView> = {}): VendorSignInView => ({
  agent_id: "claude-code",
  vendor: "Anthropic",
  app: "Claude Code",
  account_name: "Claude",
  opens_browser: true,
  installed: true,
  account: { state: "signed_in", billing: "plan", ends_at: null },
  running: null,
  last: null,
  in_use: true,
  can_sign_out: true,
  has_api_key_page: true,
  default_for_new: false,
  employees_allowed: false,
  account_of: null,
  name: null,
  used_by: [],
  ...patch,
});

export const plan = (account_id: string, patch: Partial<ChatGptPlanAccount> = {}): ChatGptPlanAccount => ({
  account_id,
  email: null,
  active: true,
  state: "ready",
  background_use: false,
  show_welcome: false,
  connected_at: "2026-12-20T10:00:00Z",
  ...patch,
});

export const probe = (provider: string, patch: Partial<LocalProbe> = {}): LocalProbe => ({
  provider,
  provider_name: provider === "ollama" ? "Ollama" : "LM Studio",
  base_url: "http://127.0.0.1:11434",
  reachable: true,
  models: ["llama"],
  latency_ms: 3,
  error: null,
  existing_account_ids: [],
  shares_default_url_with: [],
  ...patch,
});

export const service = (kind: string, patch: Partial<ProviderDescriptor> = {}): ProviderDescriptor => ({
  kind,
  name: kind === "open_router" ? "OpenRouter" : kind,
  protocol: "open_ai_chat",
  default_base_url: "https://example.com/v1",
  requires_api_key: true,
  local: false,
  notes: "",
  ...patch,
});

export const account = (id: string) => ({ id }) as ProviderAccount;
