/** Test fixtures only. Never imported by the screen. */
import type { SavingsReport, TokenConsumer, TokenCounts, TokenGroup, TokenUsageApi, TokenUsageReport } from "./types";

export function counts(extra: Partial<TokenCounts> = {}): TokenCounts {
  return { requests: 10, input_tokens: 100_000, output_tokens: 20_000, cache: null, thinking: null, known_cost_usd: 1.5, requests_with_unknown_cost: 0, ...extra };
}

export const ADA_LOW_CACHE: TokenGroup = {
  key: "emp-ada",
  label: "Ada",
  counts: counts({ cache: { cached_input_tokens: 2_000, input_tokens_reported: 100_000, requests_reported: 10 } }),
};

export const BOB_CACHED: TokenGroup = {
  key: "emp-bob",
  label: "Bob",
  counts: counts({ input_tokens: 50_000, cache: { cached_input_tokens: 40_000, input_tokens_reported: 50_000, requests_reported: 10 } }),
};

export const NO_EMPLOYEE: TokenGroup = { key: "", label: "", counts: counts({ requests: 2, input_tokens: 1_000, output_tokens: 100 }) };

/** Priced model: 60K thinking × $10/M = $0.60 of $0.80 → 75%. */
export const THINKER: TokenGroup = {
  key: "o-think",
  label: "o-think",
  provider: "openai",
  price: { input_per_million_usd: 1, cached_input_per_million_usd: 0.25, output_per_million_usd: 10 },
  counts: counts({ output_tokens: 70_000, known_cost_usd: 0.8, thinking: { thinking_tokens: 60_000, output_tokens_reported: 70_000, requests_reported: 10 } }),
};

/** Unpriced model, thinking heavy by tokens. */
export const MYSTERY: TokenGroup = {
  key: "mystery-1",
  label: "mystery-1",
  provider: "local",
  price: null,
  counts: counts({ output_tokens: 50_000, known_cost_usd: 0, requests_with_unknown_cost: 10, thinking: { thinking_tokens: 40_000, output_tokens_reported: 50_000, requests_reported: 10 } }),
};

export const RUN_BIG_TOOLS: TokenConsumer = {
  kind: "run",
  id: "run-1",
  label: "Fix login bug",
  employee_label: "Ada",
  model_id: "o-think",
  counts: counts({ input_tokens: 80_000 }),
  tool_output_tokens: 50_000,
  largest_tool_output_tokens: 30_000,
  largest_tool_name: "grep",
};

export const TASK_SMALL: TokenConsumer = {
  kind: "task",
  id: "task-1",
  label: "Write README",
  employee_label: null,
  model_id: null,
  counts: counts({ input_tokens: 5_000, output_tokens: 1_000, requests: 2, requests_with_unknown_cost: 2, known_cost_usd: 0 }),
  tool_output_tokens: null,
  largest_tool_output_tokens: null,
  largest_tool_name: null,
};

export const REPORT: TokenUsageReport = {
  totals: counts({
    requests: 42,
    input_tokens: 255_000,
    output_tokens: 160_000,
    cache: { cached_input_tokens: 42_000, input_tokens_reported: 150_000, requests_reported: 20 },
    thinking: { thinking_tokens: 100_000, output_tokens_reported: 120_000, requests_reported: 20 },
    known_cost_usd: 3.25,
    requests_with_unknown_cost: 12,
  }),
  by_company: [{ key: "co-1", label: "Acme", counts: counts({ requests: 42 }) }],
  by_employee: [ADA_LOW_CACHE, BOB_CACHED, NO_EMPLOYEE],
  by_model: [THINKER, MYSTERY],
  by_provider: [
    { key: "openai", label: "OpenAI", counts: counts({ cache: { cached_input_tokens: 42_000, input_tokens_reported: 150_000, requests_reported: 20 } }) },
    { key: "mistral", label: "Mistral", counts: counts() },
  ],
  top_consumers: [RUN_BIG_TOOLS, TASK_SMALL],
};

export const EMPTY_REPORT: TokenUsageReport = {
  totals: counts({ requests: 0, input_tokens: 0, output_tokens: 0, known_cost_usd: 0 }),
  by_company: [],
  by_employee: [],
  by_model: [],
  by_provider: [],
  top_consumers: [],
};

export const SAVINGS: SavingsReport = {
  since: "2026-12-12T00:00:00Z",
  until: "2026-12-18T12:00:00Z",
  techniques: [
    { technique: "prompt_cache", label: "Prompt caching", applied: 20, estimated_tokens_saved: 42_000, estimated_usd_saved: 0.03, method: "cached tokens × (input price − cached price)" },
    { technique: "tool_output_truncation", label: "Shorter tool outputs", applied: 7, estimated_tokens_saved: 90_000, estimated_usd_saved: null, method: "tokens cut from tool outputs before sending" },
  ],
};

const never = <T,>(): Promise<T> => new Promise<T>(() => {});

export const pendingApi: TokenUsageApi = {
  listCompanies: never,
  getUsage: never,
  getSavings: never,
};
