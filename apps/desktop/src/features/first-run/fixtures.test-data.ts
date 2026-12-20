/** Records as the backend sends them, for the guided start's tests. */
import type { LocalProbe, ProviderAccount, ProviderDescriptor } from "@/lib/api";
import type { StartCost, StartModel } from "@/lib/api-simple-start";

export const model = (id: string, account: string, cost: StartCost = "metered"): StartModel => ({
  account_id: account,
  account_name: `Account ${account}`,
  provider: cost === "test_only" ? "mock" : "open_ai",
  provider_name: "Provider",
  model_id: id,
  display_name: `Model ${id}`,
  cost,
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
