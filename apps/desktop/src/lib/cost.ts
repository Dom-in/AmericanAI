/**
 * Task cost presentation (FG-05): the estimate before a run and the meter during it.
 * Every figure comes from the backend. A missing price reads "price unknown", local
 * models read "no per-token charge", and nothing priced is ever called free.
 * No JSX; unit tested in `cost.test.ts`.
 */
import type { CapReading } from "./api-budget";
import type { CostPreview, SpendMeter, TaskSpend } from "./api-cost";
import { readingView, type ReadingView } from "./budget";
import { formatCompact, formatPricing, formatUsd, PRICING_SOURCE_LABEL } from "./format";
import { plural, t } from "./i18n";
import type { WorkTone as Tone } from "./work";

export interface PreviewView {
  /** "Mock · mock-fast", or null with `noModel` saying why. */
  model: string | null;
  noModel: string | null;
  /** "$3 / $15 per million tokens (provider-reported)", or "price unknown". */
  price: string;
  /** The estimated range, or the reason there is none. */
  estimate: string;
  /** False when `estimate` is a reason, not a figure. */
  hasFigure: boolean;
  /** Where the token figures come from. */
  basis: string;
}

const range = (low: string, high: string) => (low === high ? low : t("taskCost.range", { low, high }));

export function previewView(p: CostPreview): PreviewView {
  const model = p.model ? `${p.model.account_name || p.model.account_id} · ${p.model.model_name}` : null;
  const local = p.pricing?.source === "local";
  const price = !p.model ? t("taskCost.noModelYet") : p.pricing ? t("taskCost.price", { rates: formatPricing(p.pricing), source: PRICING_SOURCE_LABEL[p.pricing.source] }) : t("taskCost.priceUnknown");
  let estimate: string;
  let hasFigure = false;
  if (!p.model) estimate = t("taskCost.noEstimate");
  else if (!p.pricing || !p.cost) estimate = t("taskCost.priceUnknown");
  else if (local) estimate = t("taskCost.localNoCharge");
  else {
    estimate = range(formatUsd(p.cost.low_usd), formatUsd(p.cost.high_usd));
    hasFigure = true;
  }
  const b = p.basis;
  const basis =
    b.kind === "past_tasks"
      ? plural("taskCost.basisPast", b.tasks, {
          input: range(formatCompact(b.input_low), formatCompact(b.input_high)),
          output: range(formatCompact(b.output_low), formatCompact(b.output_high)),
          calls: range(String(b.requests_low), String(b.requests_high)),
        })
      : t("taskCost.basisOneCall", { input: formatCompact(b.input_tokens), output: formatCompact(b.output_reserve) });
  return { model, noModel: p.model ? null : p.no_model, price, estimate, hasFigure, basis };
}

export interface SpentView {
  /** "$0.42", "at least $0.42", "price unknown", "no per-token charge" or "nothing yet". */
  spent: string;
  /** Some requests have no known price: `spent` is a lower bound or unknown. */
  partlyUnknown: boolean;
  tokens: string | null;
  notes: string[];
}

export function spentView(s: TaskSpend): SpentView {
  const succeeded = s.requests - s.failures;
  const notes: string[] = [];
  if (s.unpriced_requests > 0) notes.push(plural("taskCost.unpricedRequests", s.unpriced_requests, { count: s.unpriced_requests }));
  if (s.local_requests > 0) notes.push(plural("taskCost.localRequests", s.local_requests, { count: s.local_requests }));
  if (s.failures > 0) notes.push(plural("taskCost.failedRequests", s.failures, { count: s.failures }));
  if (s.untokened_requests > 0) notes.push(plural("taskCost.untokenedRequests", s.untokened_requests, { count: s.untokened_requests }));
  const money = formatUsd(s.known_cost_usd);
  let spent: string;
  if (s.requests === 0 || succeeded === 0) spent = s.requests === 0 ? t("taskCost.nothingYet") : money;
  else if (s.priced_requests === 0 && s.unpriced_requests === 0) spent = t("taskCost.localNoCharge");
  else if (s.unpriced_requests > 0 && s.priced_requests === 0) spent = t("taskCost.priceUnknown");
  else if (s.unpriced_requests > 0) spent = t("taskCost.atLeast", { amount: money });
  else spent = money;
  const cache = [
    s.cache_read_tokens > 0 ? t("taskCost.cacheRead", { n: formatCompact(s.cache_read_tokens) }) : null,
    s.cache_write_tokens > 0 ? t("taskCost.cacheWrite", { n: formatCompact(s.cache_write_tokens) }) : null,
  ].filter((x): x is string => x !== null);
  const tokens =
    s.requests === 0
      ? null
      : t(cache.length > 0 ? "taskCost.tokensCached" : "taskCost.tokens", { input: formatCompact(s.input_tokens), output: formatCompact(s.output_tokens), cache: cache.join(", ") });
  return { spent, partlyUnknown: s.unpriced_requests > 0, tokens, notes };
}

const SEVERITY: Record<Tone, number> = { danger: 3, warn: 2, accent: 1, ok: 0, neutral: 0 };

/** The cap closest to stopping work: the worst tone, then the highest share used. */
export function tightestCap(readings: CapReading[]): (ReadingView & { reading: CapReading }) | null {
  let best: (ReadingView & { reading: CapReading }) | null = null;
  for (const reading of readings) {
    const v = { ...readingView(reading), reading };
    if (!best || SEVERITY[v.tone] > SEVERITY[best.tone] || (SEVERITY[v.tone] === SEVERITY[best.tone] && (v.pct ?? -1) > (best.pct ?? -1))) best = v;
  }
  return best;
}

export interface MeterView extends SpentView {
  /** The tightest cap as "$4.10 of $10.00 (41%)", or null when no cap applies. */
  cap: string | null;
  capTone: Tone;
  /** Share of the tightest cap used, when known. */
  capPct: number | null;
  /** At or past the gate's warning share. */
  warning: boolean;
}

export function meterView(m: SpendMeter): MeterView {
  const spent = spentView(m.spend);
  const cap = tightestCap(m.caps);
  if (!cap) return { ...spent, cap: null, capTone: "neutral", capPct: null, warning: false };
  const period = t(`taskCost.period.${cap.reading.cap.period}`);
  const text = cap.pct === null ? t("taskCost.capUnknownShare", { used: cap.used, cap: cap.cap, period }) : t("taskCost.capShare", { used: cap.used, cap: cap.cap, pct: cap.pct, period });
  return { ...spent, cap: text, capTone: cap.tone, capPct: cap.pct, warning: cap.pct !== null && cap.pct >= m.warn_pct };
}

/** Query keys: spend lives under "usage" (refreshed by every model request), the estimate under "tasks". */
export const costKeys = {
  preview: (taskId: string) => ["tasks", "cost-preview", taskId] as const,
  meter: (taskId: string) => ["usage", "task-spend", taskId] as const,
};
