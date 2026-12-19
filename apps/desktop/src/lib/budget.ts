/**
 * Budget presentation: figures, limits typed by the owner and which choices an
 * incident allows. Every spend figure comes from the backend; an unknown price
 * is shown as unknown, never as $0. No JSX; unit tested in `budget.test.ts`.
 */
import type { CapReading, Incident, IncidentKind, Limit, Metric, Resolution } from "./api-budget";
import { formatMoney, formatNumber, plural, t } from "./i18n";
import type { WorkTone as Tone } from "./work";

/** Micros (millionths of the major unit) per major unit: spend is compared in micros. */
export const MICROS_PER_UNIT = 1_000_000;
/** The only currency spend is recorded in (aai-budget `RECORDED_CURRENCY`). */
export const RECORDED_CURRENCY = "USD";

/** An amount in comparison units: micros for money, tokens for tokens. */
export function formatUnits(metric: Metric, units: number, currency = RECORDED_CURRENCY): string {
  return metric === "money" ? formatMoney(units / MICROS_PER_UNIT, currency) : plural("budgets.tokens", units, { n: formatNumber(units) });
}

export function formatLimit(limit: Limit): string {
  return limit.metric === "money" ? formatMoney(limit.amount.minor / 100, limit.amount.currency) : plural("budgets.tokens", limit.tokens, { n: formatNumber(limit.tokens) });
}

export interface ReadingView {
  /** What is used this period, as text. "Unknown" when nothing priced is known but unpriced use exists. */
  used: string;
  cap: string;
  /** Share of the cap used, 0..100+, or null when it cannot be known. */
  pct: number | null;
  /** Some of the use has no known price or token count: `used` is a lower bound. */
  partlyUnknown: boolean;
  unknownRequests: number;
  tone: Tone;
}

/** One cap reading as the owner sees it. */
export function readingView(r: CapReading): ReadingView {
  const metric = r.cap.limit.metric;
  const currency = r.cap.limit.metric === "money" ? r.cap.limit.amount.currency : RECORDED_CURRENCY;
  const used = r.recorded + r.held;
  const unknownRequests = r.unknown_requests + (metric === "money" ? r.held_unpriced : 0);
  const partlyUnknown = unknownRequests > 0;
  const cap = formatUnits(metric, r.cap_units, currency);
  if (partlyUnknown && used === 0) return { used: t("budgets.unknown"), cap, pct: null, partlyUnknown, unknownRequests, tone: "warn" };
  const pct = r.cap_units > 0 ? Math.round((used / r.cap_units) * 100) : null;
  const text = formatUnits(metric, used, currency);
  const tone: Tone = pct !== null && pct >= 100 ? "danger" : (pct !== null && pct >= 80) || partlyUnknown ? "warn" : "ok";
  return { used: partlyUnknown ? t("budgets.atLeast", { amount: text }) : text, cap, pct, partlyUnknown, unknownRequests, tone };
}

/**
 * Spaces and underscores are dropped. A comma before one or two final digits is a decimal
 * comma ("12,50"); commas between groups of three are thousands ("1,000"). Anything else
 * with a comma is left as is, so it fails the check below instead of being misread.
 */
function normalizeNumber(text: string): string {
  const s = text.trim().replace(/[\s_\u00a0\u202f]/g, "");
  if (/^\d+,\d{1,2}$/.test(s)) return s.replace(",", ".");
  if (/^\d{1,3}(,\d{3})+(\.\d+)?$/.test(s)) return s.replace(/,/g, "");
  return s;
}

export type LimitInput = { ok: true; limit: Limit } | { ok: false; problem: string };

/** The owner's typed cap: a dollar amount with up to two decimals, or a whole number of tokens. */
export function parseLimit(metric: Metric, text: string, currency = RECORDED_CURRENCY): LimitInput {
  const s = normalizeNumber(text);
  if (!s) return { ok: false, problem: t("budgets.enterAmount") };
  if (metric === "money") {
    if (!/^\d+(\.\d{1,2})?$/.test(s)) return { ok: false, problem: t("budgets.badMoney") };
    const [whole, frac = ""] = s.split(".");
    const minor = Number(whole) * 100 + Number(frac.padEnd(2, "0"));
    if (!Number.isSafeInteger(minor) || minor <= 0) return { ok: false, problem: t("budgets.mustBePositive") };
    return { ok: true, limit: { metric: "money", amount: { minor, currency } } };
  }
  if (!/^\d+$/.test(s)) return { ok: false, problem: t("budgets.badTokens") };
  const tokens = Number(s);
  if (!Number.isSafeInteger(tokens) || tokens <= 0) return { ok: false, problem: t("budgets.mustBePositive") };
  return { ok: true, limit: { metric: "tokens", tokens } };
}

/** The value to prefill when editing a limit. */
export function limitInputValue(limit: Limit): string {
  return limit.metric === "money" ? (limit.amount.minor / 100).toFixed(2) : String(limit.tokens);
}

export type ResolutionChoice = Resolution["choice"];

/** Choices the backend accepts for an incident kind (aai-budget `Resolution::allowed_for`). */
export function choicesFor(kind: IncidentKind): ResolutionChoice[] {
  switch (kind) {
    case "warning":
      return ["raise_and_resume", "dismiss"];
    case "hard_stop":
      return ["raise_and_resume", "keep_paused"];
    case "unpriced":
      return ["keep_paused"];
  }
}

export const INCIDENT_TONE: Record<IncidentKind, Tone> = { warning: "warn", hard_stop: "danger", unpriced: "warn" };

/** The cap an incident was raised against, as text (stored amount: minor units or tokens). */
export function incidentCap(i: Incident): string {
  return i.metric === "money" ? formatMoney(i.cap_amount / 100, i.currency ?? RECORDED_CURRENCY) : plural("budgets.tokens", i.cap_amount, { n: formatNumber(i.cap_amount) });
}

/** Use when the incident opened (comparison units). An unpriced incident's use is not known. */
export function incidentUsed(i: Incident): string {
  if (i.kind === "unpriced") return t("budgets.unknown");
  return formatUnits(i.metric, i.used_units, i.currency ?? RECORDED_CURRENCY);
}

/** Query-key root for every budget query; invalidated after any change. */
export const BUDGET_KEY = ["budget"] as const;
