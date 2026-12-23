/** Test fixtures only. The wizard never imports this file. */
import type { CompanyWizardApi, ConnectedPoolItem, EligibilityReport, WizardTemplate } from "./types";

const caps = { tools: "yes", structured_output: "yes", vision: "unknown" } as const;

export const OPUS: ConnectedPoolItem = {
  id: "acc-claude:opus",
  connection: "subscription",
  provider: "anthropic",
  provider_name: "Anthropic",
  account_id: "acc-claude",
  account_name: "Signed in as owner",
  model_id: "opus",
  display_name: "Big Model",
  tier: "frontier",
  status: "ready",
  status_message: null,
  capabilities: caps,
  context_window: 200000,
};

export const GEMINI: ConnectedPoolItem = {
  ...OPUS,
  id: "acc-gem:pro",
  connection: "api_key",
  provider: "google",
  provider_name: "Google",
  account_id: "acc-gem",
  account_name: "Work key",
  model_id: "pro",
  display_name: "Pro Model",
  tier: "frontier",
};

export const LOCAL_SMALL: ConnectedPoolItem = {
  ...OPUS,
  id: "acc-ollama:small",
  connection: "local",
  provider: "ollama",
  provider_name: "Ollama",
  account_id: "acc-ollama",
  account_name: "This computer",
  model_id: "small",
  display_name: "Small Local",
  tier: "light",
};

export const SIGNED_OUT: ConnectedPoolItem = {
  ...OPUS,
  id: "acc-old:opus",
  account_id: "acc-old",
  account_name: "Old sign-in",
  status: "needs_sign_in",
};

/** Ready and strong enough, but its limit is reached: the backend pool leaves it out. */
export const LIMITED: ConnectedPoolItem = {
  ...GEMINI,
  id: "acc-gem2:pro",
  account_id: "acc-gem2",
  account_name: "Spare key",
  status: "limit_reached",
  status_message: null,
};

export const POOL: ConnectedPoolItem[] = [LOCAL_SMALL, GEMINI, OPUS, SIGNED_OUT];

export const REPORT: EligibilityReport = {
  minimum_tier: "frontier",
  steps: {
    [OPUS.id]: { owner_choice: false, eligible: true, reason: null },
    [GEMINI.id]: { owner_choice: false, eligible: true, reason: null },
    [LOCAL_SMALL.id]: { owner_choice: false, eligible: false, reason: "A CEO needs a Frontier model; Small Local is Light." },
    [SIGNED_OUT.id]: { owner_choice: false, eligible: true, reason: null },
  },
};

export const TEMPLATES: WizardTemplate[] = [
  { id: "software_studio", name: "Software Studio", description: "Builds software.", mission: "Ship good software.", headcount: 9, departments: ["Engineering", "Design"] },
  { id: "solo_founder", name: "Solo Founder", description: "One person and helpers.", mission: null, headcount: 3, departments: [] },
];

const never = <T,>() => new Promise<T>(() => {});

export const pendingApi: CompanyWizardApi = {
  listTemplates: never,
  listConnectedPool: never,
  listBossApps: never,
  checkEligibility: never,
  rateModel: never,
  proposeChain: never,
  createCompany: never,
};
