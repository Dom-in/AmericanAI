/**
 * Data types for the Token use screen and the `TokenUsageApi` adapter.
 *
 * Every number here is real usage the adapter read from `model_usage` (or,
 * for savings, from the context engine's report). The screen never fills a
 * gap with a guess: a field that is `null` is shown as "not reported" or
 * "price unknown".
 *
 * Token conventions (the adapter normalises providers to these):
 * - `input_tokens` is all prompt tokens, cached ones included.
 * - `cached_input_tokens` is the part of `input_tokens` read from the
 *   provider's prompt cache (OpenAI `prompt_tokens_details.cached_tokens`,
 *   Anthropic `cache_read_input_tokens`, Gemini `cachedContentTokenCount`).
 * - `output_tokens` is all generated tokens, thinking ones included.
 * - `thinking_tokens` is the part of `output_tokens` spent on reasoning
 *   (OpenAI `reasoning_tokens`, Anthropic thinking, Gemini `thoughtsTokenCount`).
 */

export type IsoDateTime = string;

/** Ways to group usage. */
export type GroupBy = "company" | "employee" | "model" | "provider";

export interface CompanyRef {
  id: string;
  name: string;
}

/** Price per million tokens in US dollars, as known to the model catalogue. */
export interface ModelPrice {
  input_per_million_usd: number;
  /** `null` when the provider has no separate cached-input price. */
  cached_input_per_million_usd: number | null;
  output_per_million_usd: number;
}

/**
 * Cached-input figures, counted only over requests whose provider reported
 * a cached count. `null` on `TokenCounts` means no request in the group
 * reported one: shown as "not reported", never as 0%.
 */
export interface CacheCounts {
  cached_input_tokens: number;
  /** Input tokens of the requests that reported a cached count (the rate's denominator). */
  input_tokens_reported: number;
  requests_reported: number;
}

/** Thinking figures, counted only over requests that reported them. */
export interface ThinkingCounts {
  thinking_tokens: number;
  /** Output tokens of the requests that reported thinking tokens. */
  output_tokens_reported: number;
  requests_reported: number;
}

export interface TokenCounts {
  requests: number;
  input_tokens: number;
  output_tokens: number;
  cache: CacheCounts | null;
  thinking: ThinkingCounts | null;
  /** Sum of the recorded `cost_usd` values that are known. */
  known_cost_usd: number;
  /** Requests whose cost is unknown (no price): left out of `known_cost_usd`. */
  requests_with_unknown_cost: number;
}

export interface TokenGroup {
  /** Stable id: company id, employee id, model id or provider kind. Empty string for "no employee". */
  key: string;
  label: string;
  counts: TokenCounts;
  /** Only on model groups: the model's price, `null` when unknown. */
  price?: ModelPrice | null;
  /** On employee and model groups: the provider kind, when it is one. */
  provider?: string | null;
}

/** One run or task, ranked by total tokens. */
export interface TokenConsumer {
  kind: "run" | "task";
  id: string;
  label: string;
  employee_label: string | null;
  /** The model used most in it; `null` when mixed or unknown. */
  model_id: string | null;
  counts: TokenCounts;
  /** Tokens that came back from tool calls and were sent to the model; `null` when not measured. */
  tool_output_tokens: number | null;
  /** The largest single tool output, in tokens; `null` when not measured. */
  largest_tool_output_tokens: number | null;
  largest_tool_name: string | null;
}

export interface UsageQuery {
  since: IsoDateTime;
  until: IsoDateTime | null;
  /** `null` for all companies. */
  company_id: string | null;
}

export interface TokenUsageReport {
  totals: TokenCounts;
  by_company: TokenGroup[];
  by_employee: TokenGroup[];
  by_model: TokenGroup[];
  by_provider: TokenGroup[];
  /** Highest total tokens first. The adapter returns at most 20. */
  top_consumers: TokenConsumer[];
}

/*
 * Savings. PROPOSED: `crates/aai-context` does not exist yet. When it lands,
 * replace these with its `SavingsReport` (or map it in the adapter).
 */

/** PROPOSED: one context-saving technique and what it is estimated to have saved. */
export interface SavingsTechnique {
  /** e.g. "prompt_cache", "context_trim", "tool_output_truncation", "summarise_history", "code_index". */
  technique: string;
  label: string;
  /** How many times it was applied in the period. */
  applied: number;
  /** Estimated tokens not sent; always an estimate. */
  estimated_tokens_saved: number;
  /** Estimated dollars saved; `null` when the prices involved are unknown. */
  estimated_usd_saved: number | null;
  /** One line on how the estimate was made, from the context engine. */
  method: string;
}

/** PROPOSED: mirrors the coming `aai_context::SavingsReport`. */
export interface SavingsReport {
  since: IsoDateTime;
  until: IsoDateTime;
  techniques: SavingsTechnique[];
}

/**
 * The adapter. The screen never calls Tauri itself; see README.md for the
 * commands to map. Keep the object's identity stable: the screen reloads
 * when `api` changes.
 */
export interface TokenUsageApi {
  listCompanies(): Promise<CompanyRef[]>;
  getUsage(query: UsageQuery): Promise<TokenUsageReport>;
  /** `null` while the context engine has no report (or does not exist yet). */
  getSavings(query: UsageQuery): Promise<SavingsReport | null>;
}
