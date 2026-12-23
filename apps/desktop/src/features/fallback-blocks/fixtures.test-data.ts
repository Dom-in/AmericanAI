/** Test fixtures only. Never imported by the editor itself. */
import type { ChainStep, EligibilityReport, FallbackChainApi, ModelOption, TryStep } from "./types";

export const MODELS: ModelOption[] = [
  { provider: "anthropic", provider_name: "Anthropic", account_id: "acc-a1", account_name: "Work key", model_id: "big-1", display_name: "Big One", tier: "frontier", local: false, available: true },
  { provider: "anthropic", provider_name: "Anthropic", account_id: "acc-a2", account_name: "Personal key", model_id: "big-1", display_name: "Big One", tier: "strong", local: false, available: true },
  { provider: "anthropic", provider_name: "Anthropic", account_id: "acc-a1", account_name: "Work key", model_id: "small-1", display_name: "Small One", tier: "light", local: false, available: true },
  { provider: "open_ai", provider_name: "OpenAI", account_id: "acc-o1", account_name: "Team", model_id: "mid-2", display_name: "Mid Two", tier: "standard", local: false, available: false },
  { provider: "ollama", provider_name: "Ollama", account_id: "acc-l1", account_name: "This PC", model_id: "tiny-3", display_name: "Tiny Three", tier: "unrated", local: true, available: true },
];

export const tryStep = (id: string, over: Partial<TryStep> = {}): TryStep => ({
  id,
  type: "try",
  target: { kind: "provider", provider: "anthropic", model_id: "big-1" },
  max_attempts: 2,
  on_failure: ["any"],
  ...over,
});

export const CHAIN: ChainStep[] = [
  tryStep("t1"),
  { id: "w1", type: "wait", seconds: 30 },
  tryStep("t2", { target: { kind: "account", account_id: "acc-a1", model_id: "small-1" }, on_failure: ["rate_limited"] }),
  { id: "e1", type: "ask_owner" },
];

export const ELIGIBLE: EligibilityReport = {
  minimum_tier: "strong",
  steps: { t1: { owner_choice: false, eligible: true, reason: null }, t2: { owner_choice: false, eligible: true, reason: null } },
};

export const T2_INELIGIBLE: EligibilityReport = {
  minimum_tier: "strong",
  steps: { t1: { owner_choice: false, eligible: true, reason: null }, t2: { owner_choice: false, eligible: false, reason: "A CEO needs a Strong or Frontier model; Small One is Light." } },
};

/** As the backend reports t2 after a reload, once the owner kept it with its warning: allowed by their choice. */
export const T2_CHOSEN: EligibilityReport = {
  minimum_tier: "strong",
  steps: { t1: { owner_choice: false, eligible: true, reason: null }, t2: { owner_choice: true, eligible: true, reason: "A CEO needs a Strong or Frontier model; Small One is Light." } },
};

/** An adapter whose calls never settle, for rendering tests. */
export const pendingApi: FallbackChainApi = {
  getChain: () => new Promise(() => {}),
  saveChain: () => new Promise(() => {}),
  proposeChain: () => new Promise(() => {}),
  listModels: () => new Promise(() => {}),
  checkEligibility: () => new Promise(() => {}),
};
