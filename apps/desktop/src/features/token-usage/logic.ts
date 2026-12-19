/**
 * Pure logic for the Token use screen: rates, cost wording and suggestions.
 * Nothing here invents a number. A rate whose inputs were not reported is
 * `null`, and a suggestion is made only from figures the adapter returned.
 */
import { formatMoney, formatNumber, plural, t } from "@/lib/i18n";
import type { GroupBy, SavingsReport, TokenConsumer, TokenCounts, TokenGroup, TokenUsageReport } from "./types";

export const EMPTY_COUNTS: TokenCounts = { requests: 0, input_tokens: 0, output_tokens: 0, cache: null, thinking: null, known_cost_usd: 0, requests_with_unknown_cost: 0 };

/** Suggestion thresholds. A group needs enough traffic before it is judged. */
export const RULES = {
  /** Minimum requests and input tokens before cache use is judged. */
  cacheMinRequests: 5,
  cacheMinInputTokens: 20_000,
  /** Below this hit rate, prompts are "rarely cached". */
  cacheLowRate: 0.1,
  /** Thinking share of a model's known cost that is worth a note. */
  thinkingCostShare: 0.5,
  /** Without a price: thinking share of output tokens worth a note. */
  thinkingOutputShare: 0.7,
  thinkingMinTokens: 10_000,
  /** One tool output at least this large is "large". */
  largeToolOutputTokens: 20_000,
  /** Or tool outputs making up at least this share of a run's input. */
  toolOutputInputShare: 0.5,
  toolOutputMinTokens: 10_000,
} as const;

/** Compact token counts in the current locale: 950 -> "950", 12_340 -> "12.3K", 123_456 -> "123K". */
export function formatCompact(n: number): string {
  const abs = Math.abs(n);
  if (abs < 1000) return formatNumber(Math.round(n));
  const unit = abs >= 1e9 ? 1e9 : abs >= 1e6 ? 1e6 : 1e3;
  return formatNumber(n, { notation: "compact", maximumFractionDigits: abs / unit >= 100 ? 0 : 1 });
}

/** US dollars in the current locale; amounts under a dollar keep meaningful precision. */
export function formatUsd(amount: number): string {
  const abs = Math.abs(amount);
  if (abs === 0 || abs >= 1) return formatMoney(amount);
  if (abs >= 0.01) return formatMoney(amount, "USD", { minimumFractionDigits: 2, maximumFractionDigits: 4 });
  return formatMoney(amount, "USD", { minimumSignificantDigits: 2, maximumSignificantDigits: 2 });
}

export const totalTokens = (c: TokenCounts): number => c.input_tokens + c.output_tokens;

const ratio = (part: number, whole: number): number => (whole > 0 ? Math.min(1, Math.max(0, part / whole)) : 0);

/** Share of input tokens served from cache, over requests that reported it; `null` when none did. */
export function cacheHitRate(c: TokenCounts): number | null {
  if (!c.cache || c.cache.input_tokens_reported <= 0) return null;
  return ratio(c.cache.cached_input_tokens, c.cache.input_tokens_reported);
}

/** Share of output tokens spent thinking, over requests that reported it; `null` when none did. */
export function thinkingShare(c: TokenCounts): number | null {
  if (!c.thinking || c.thinking.output_tokens_reported <= 0) return null;
  return ratio(c.thinking.thinking_tokens, c.thinking.output_tokens_reported);
}

/** "62%", "<1%" for a small non-zero share, "0%" for none. */
export function percent(share: number): string {
  if (share > 0 && share < 0.01) return `<${formatNumber(0.01, { style: "percent" })}`;
  return formatNumber(Math.round(share * 100) / 100, { style: "percent" });
}

export interface CostView {
  /** The figure to show: a dollar amount, "price unknown" or "—" for no requests. */
  text: string;
  /** Requests left out of the amount, worded; `null` when every request is priced. */
  note: string | null;
  unknown: boolean;
}

/** How to show a group's cost. Unknown prices are never counted as $0. */
export function costView(c: TokenCounts): CostView {
  if (c.requests === 0) return { text: "—", note: null, unknown: false };
  if (c.requests_with_unknown_cost >= c.requests) return { text: t("tokenUsage.priceUnknown"), note: null, unknown: true };
  const note = c.requests_with_unknown_cost > 0 ? plural("tokenUsage.costNote", c.requests_with_unknown_cost) : null;
  return { text: formatUsd(c.known_cost_usd), note, unknown: false };
}

/** The note under the cost total, or `null` when every request had a price. */
export function costTotalNote(c: TokenCounts): string | null {
  if (c.requests_with_unknown_cost <= 0) return null;
  return plural("tokenUsage.costTotalNote", c.requests_with_unknown_cost);
}

/** Cached-input cell text: "12.3K (62%)" or "not reported". */
export function cacheText(c: TokenCounts): string {
  const rate = cacheHitRate(c);
  if (!c.cache || rate == null) return t("tokenUsage.notReported");
  return `${formatCompact(c.cache.cached_input_tokens)} (${percent(rate)})`;
}

/** Thinking cell text: "40K" or "not reported". */
export function thinkingText(c: TokenCounts): string {
  return c.thinking ? formatCompact(c.thinking.thinking_tokens) : t("tokenUsage.notReported");
}

/** Partial-reporting note, e.g. "reported by 3 of 10 requests", or `null` when all or none reported. */
export function reportedNote(reported: number | undefined, requests: number): string | null {
  if (reported == null || reported <= 0 || reported >= requests) return null;
  return plural("tokenUsage.reportedBy", requests, { reported });
}

export function groupsFor(report: TokenUsageReport, by: GroupBy): TokenGroup[] {
  const groups = by === "company" ? report.by_company : by === "employee" ? report.by_employee : by === "model" ? report.by_model : report.by_provider;
  return [...groups].filter((g) => g.counts.requests > 0).sort((a, b) => totalTokens(b.counts) - totalTokens(a.counts));
}

/**
 * Thinking tokens' share of a model's known cost. Thinking is billed as
 * output, so it is `thinking tokens × output price`. `null` unless the price
 * is known, every request was priced and thinking was reported.
 */
export function thinkingCostShare(group: TokenGroup): number | null {
  const c = group.counts;
  if (!group.price || !c.thinking || c.known_cost_usd <= 0 || c.requests_with_unknown_cost > 0) return null;
  const cost = (c.thinking.thinking_tokens * group.price.output_per_million_usd) / 1e6;
  return ratio(cost, c.known_cost_usd);
}

export type SuggestionKind = "rarely_cached" | "thinking_cost" | "thinking_tokens" | "large_tool_output";

export interface Suggestion {
  id: string;
  kind: SuggestionKind;
  title: string;
  detail: string;
  /** Tokens the finding is about; used to rank suggestions. */
  weight: number;
}

function rarelyCached(groups: readonly TokenGroup[], noun: string): Suggestion[] {
  return groups.flatMap((g): Suggestion[] => {
    const rate = cacheHitRate(g.counts);
    const cache = g.counts.cache;
    if (rate == null || !cache || cache.requests_reported < RULES.cacheMinRequests || cache.input_tokens_reported < RULES.cacheMinInputTokens || rate >= RULES.cacheLowRate) return [];
    return [
      {
        id: `cache:${noun}:${g.key}`,
        kind: "rarely_cached",
        title: t("tokenUsage.rarelyCachedTitle", { name: g.label }),
        detail: t("tokenUsage.rarelyCachedDetail", { rate: percent(rate), tokens: formatCompact(cache.input_tokens_reported), requests: plural("tokenUsage.requests", cache.requests_reported) }),
        weight: cache.input_tokens_reported - cache.cached_input_tokens,
      },
    ];
  });
}

function thinkingHeavy(models: readonly TokenGroup[]): Suggestion[] {
  return models.flatMap((g): Suggestion[] => {
    const th = g.counts.thinking;
    if (!th || th.thinking_tokens < RULES.thinkingMinTokens) return [];
    const costShare = thinkingCostShare(g);
    if (costShare != null) {
      if (costShare < RULES.thinkingCostShare) return [];
      return [
        {
          id: `thinking-cost:${g.key}`,
          kind: "thinking_cost",
          title: t("tokenUsage.thinkingCostTitle", { share: percent(costShare), name: g.label }),
          detail: t("tokenUsage.thinkingCostDetail", { tokens: formatCompact(th.thinking_tokens), cost: formatUsd(g.counts.known_cost_usd) }),
          weight: th.thinking_tokens,
        },
      ];
    }
    const share = thinkingShare(g.counts);
    if (share == null || share < RULES.thinkingOutputShare) return [];
    return [
      {
        id: `thinking-tokens:${g.key}`,
        kind: "thinking_tokens",
        title: t("tokenUsage.thinkingOutputTitle", { share: percent(share), name: g.label }),
        detail: t("tokenUsage.thinkingOutputDetail", { tokens: formatCompact(th.thinking_tokens), output: formatCompact(th.output_tokens_reported) }),
        weight: th.thinking_tokens,
      },
    ];
  });
}

function largeToolOutputs(consumers: readonly TokenConsumer[]): Suggestion[] {
  return consumers.flatMap((c): Suggestion[] => {
    const largest = c.largest_tool_output_tokens;
    const tool = c.tool_output_tokens;
    const bigOne = largest != null && largest >= RULES.largeToolOutputTokens;
    const bigShare = tool != null && tool >= RULES.toolOutputMinTokens && c.counts.input_tokens > 0 && tool / c.counts.input_tokens >= RULES.toolOutputInputShare;
    if (!bigOne && !bigShare) return [];
    const parts: string[] = [];
    if (bigOne) parts.push(c.largest_tool_name ? t("tokenUsage.toolOneOutputNamed", { tool: c.largest_tool_name, tokens: formatCompact(largest) }) : t("tokenUsage.toolOneOutput", { tokens: formatCompact(largest) }));
    if (tool != null && bigShare) parts.push(t("tokenUsage.toolShare", { share: percent(ratio(tool, c.counts.input_tokens)), tokens: formatCompact(c.counts.input_tokens) }));
    return [
      {
        id: `tools:${c.kind}:${c.id}`,
        kind: "large_tool_output",
        title: t(c.kind === "run" ? "tokenUsage.toolTitleRun" : "tokenUsage.toolTitleTask", { label: c.label }),
        detail: t("tokenUsage.toolDetail", { parts: parts.join("; ") }),
        weight: tool ?? largest ?? 0,
      },
    ];
  });
}

/** Suggestions computed from the report, largest first. */
export function buildSuggestions(report: TokenUsageReport): Suggestion[] {
  return [...rarelyCached(report.by_employee.filter((g) => g.key !== ""), "employee"), ...thinkingHeavy(report.by_model), ...largeToolOutputs(report.top_consumers)].sort((a, b) => b.weight - a.weight);
}

/** Providers with traffic that reported no cached tokens at all. */
export function providersWithoutCacheReports(report: TokenUsageReport): TokenGroup[] {
  return report.by_provider.filter((g) => g.counts.requests > 0 && g.counts.cache == null);
}

export interface SavingsTotals {
  tokens: number;
  /** Sum of the dollar estimates that exist; `null` when none exist. */
  usd: number | null;
  /** Techniques whose dollar estimate is missing. */
  usdMissing: number;
}

export function savingsTotals(report: SavingsReport): SavingsTotals {
  const priced = report.techniques.filter((t) => t.estimated_usd_saved != null);
  return {
    tokens: report.techniques.reduce((sum, t) => sum + t.estimated_tokens_saved, 0),
    usd: priced.length > 0 ? priced.reduce((sum, t) => sum + (t.estimated_usd_saved ?? 0), 0) : null,
    usdMissing: report.techniques.length - priced.length,
  };
}

/** Bar width for a share of the largest value, as a CSS percentage. */
export function barWidth(value: number, max: number): string {
  return `${ratio(value, max) * 100}%`;
}
