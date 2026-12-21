/** Pure display formatters. No value is ever invented: unknown inputs render as an explicit "unknown" marker. */
import type { InfoSource, IsoDateTime, Pricing } from "./api";
import { formatDate as formatIntlDate, formatMoney, formatNumber, getLocale, localizeFields, t } from "./i18n";

export const UNKNOWN = "—";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
export { plural };

// Intl formatters are costly to build and `toLocale*String` builds one per call.
// Long lists format thousands of values per render, so each one is built once.
// The formatters follow the app language and are cached per language in lib/i18n.
const fmt = (options: Intl.DateTimeFormatOptions) => ({ format: (d: Date) => formatIntlDate(d, options) });
const INT = { format: (n: number) => formatNumber(n, { maximumFractionDigits: 0 }) };
/** A number with this many decimals, written the way the app language writes it: 3.45 in English, 3,45 in Polish. */
export const fixed = (n: number, min: number, max = min) => formatNumber(n, { minimumFractionDigits: min, maximumFractionDigits: max });
const DAY_THIS_YEAR = fmt({ month: "short", day: "numeric" });
const DAY_WITH_YEAR = fmt({ month: "short", day: "numeric", year: "numeric" });
const DATE_TIME = fmt({ month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit", second: "2-digit" });
const CLOCK = fmt({ hour: "numeric", minute: "2-digit" });
const DAY_CLOCK = fmt({ month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
const YEAR_DAY_CLOCK = fmt({ month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit" });
// Same output as `Date.prototype.toLocaleDateString()` with no arguments (the system locale).
const DATE = new Intl.DateTimeFormat();

/** 1234 -> "1,234". */
export function formatInt(n: number): string {
  return INT.format(Math.round(n));
}

/** Compact token counts: 950 -> "950", 12_340 -> "12.3K", 2_500_000 -> "2.5M". */
export function formatCompact(n: number): string {
  const abs = Math.abs(n);
  if (abs < 1000) return String(Math.round(n));
  const units: [number, string][] = [
    [1e3, "K"],
    [1e6, "M"],
    [1e9, "B"],
  ];
  let i = units.findLastIndex(([size]) => abs >= size);
  const round = (index: number): number => {
    const value = n / (units[index]?.[0] ?? 1);
    return Number(value.toFixed(Math.abs(value) >= 100 ? 0 : 1));
  };
  let value = round(i);
  // Rounding can carry into the next unit (999_950 would print as "1000K").
  if (Math.abs(value) >= 1000 && i < units.length - 1) {
    i += 1;
    value = round(i);
  }
  return `${fixed(value, 0, 1)}${units[i]?.[1] ?? ""}`;
}

/** Token counts reported by a provider; `null` means it reported nothing. */
export function formatTokens(n: number | null | undefined): string {
  return n == null ? UNKNOWN : formatCompact(n);
}

/**
 * US dollars in the app language ("$12.50", in Polish "12,50 USD"). Small amounts keep enough precision to be meaningful:
 * 0 -> "$0.00", 0.00042 -> "$0.00042", 0.0421 -> "$0.0421", 12.5 -> "$12.50".
 */
export function formatUsd(amount: number): string {
  const usd = (min: number, max: number) => formatMoney(amount, "USD", { minimumFractionDigits: min, maximumFractionDigits: max });
  const abs = Math.abs(amount);
  if (abs === 0 || abs >= 1) return usd(2, 2);
  if (abs >= 0.01) return usd(2, 4);
  // Below a cent: two significant digits.
  const digits = Math.min(8, Math.max(2, 1 - Math.floor(Math.log10(abs))));
  return usd(digits, digits);
}

/** Cost of one request; `null` means the cost is unknown, which is not the same as free. */
export function formatCost(cost: number | null | undefined): string {
  return cost == null ? t("lib.costUnknown") : formatUsd(cost);
}

/** 840 -> "840 ms", 2340 -> "2.3 s", 75_000 -> "1 min 15 s". */
export function formatLatency(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${fixed(seconds, 1)} s`;
  const m = Math.floor(seconds / 60);
  const s = Math.round(seconds - m * 60);
  return s === 0 ? `${m} min` : `${m} min ${s} s`;
}

/** Binary sizes as Windows shows them: 2_019_393_189 -> "1.88 GB". */
/** A path as the computer shows it: on Windows with backslashes only, even when parts were joined with "/". */
export function shownPath(path: string): string {
  return /^[A-Za-z]:[\\/]|\\/.test(path) ? path.replace(/\//g, "\\") : path;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null) return UNKNOWN;
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i += 1;
  }
  return `${fixed(value, value >= 100 ? 0 : value >= 10 ? 1 : 2)} ${units[i]}`;
}

/** Context windows: 8192 -> "8.2K", 200_000 -> "200K", 1_048_576 -> "1M". */
export function formatContext(tokens: number | null | undefined): string {
  return tokens == null ? UNKNOWN : formatCompact(tokens);
}

export const PRICING_SOURCE_LABEL: Record<InfoSource, string> = {
  provider: "from the AI service",
  user: "set by you",
  local: "local, no per-token charge",
  unknown: "unknown",
};
localizeFields(PRICING_SOURCE_LABEL, "lib.pricingSource", ["provider", "user", "local", "unknown"]);

/**
 * Input / output price per MTok in the current locale's money format: "$3 / $15".
 * A zero price shows as "$0 / $0", never as "Free": a priced service is never described as free.
 */
export function formatPricing(pricing: Pricing | null): string {
  if (!pricing) return t("lib.unknown");
  const rate = (v: number) => formatMoney(v, "USD", { minimumFractionDigits: 0, maximumFractionDigits: 4 });
  return `${rate(pricing.input_per_mtok)} / ${rate(pricing.output_per_mtok)}`;
}

/** Relative time for feeds: "just now", "4 min ago", "3 h ago", "yesterday", then a date. */
export function formatRelative(iso: IsoDateTime | null | undefined, now: Date = new Date()): string {
  if (!iso) return t("lib.never");
  const then = new Date(iso);
  if (Number.isNaN(then.getTime())) return UNKNOWN;
  const seconds = Math.round((now.getTime() - then.getTime()) / 1000);
  if (seconds < 0) return formatUntil(iso, now);
  if (seconds < 45) return t("lib.justNow");
  if (seconds < 3600) return t("lib.minAgo", { n: Math.max(1, Math.round(seconds / 60)) });
  if (seconds < 86_400) return t("lib.hAgo", { n: Math.round(seconds / 3600) });
  if (seconds < 172_800) return t("lib.yesterday");
  if (seconds < 7 * 86_400) return t("lib.daysAgo", { count: Math.floor(seconds / 86_400) });
  return (then.getFullYear() === now.getFullYear() ? DAY_THIS_YEAR : DAY_WITH_YEAR).format(then);
}

/** Time remaining until a future instant: "in 40 s", "in 12 min", "in 5 h". Past instants return "now". */
export function formatUntil(iso: IsoDateTime, now: Date = new Date()): string {
  const seconds = Math.round((new Date(iso).getTime() - now.getTime()) / 1000);
  if (!(seconds > 0)) return t("lib.now");
  if (seconds < 60) return t("lib.inS", { n: seconds });
  if (seconds < 3600) return t("lib.inMin", { n: Math.ceil(seconds / 60) });
  if (seconds < 86_400) return t("lib.inH", { n: Math.ceil(seconds / 3600) });
  return t("lib.inDays", { count: Math.ceil(seconds / 86_400) });
}

export function formatDateTime(iso: IsoDateTime): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  return DATE_TIME.format(d);
}

/** Short calendar date in the system locale, as `toLocaleDateString()` gives it. */
export function formatDate(iso: IsoDateTime): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  // English keeps the system's own date order; other languages use their own.
  return getLocale() === "en" ? DATE.format(d) : formatIntlDate(d, { dateStyle: "short" });
}

export function formatClock(iso: IsoDateTime): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  return CLOCK.format(d);
}

/**
 * When a message was sent, short, in local time and the app language: the
 * clock for today ("14:05"), with the day before that ("Dec 19, 14:05") and
 * the year when it is another year. The full date goes in the hover title
 * ({@link formatDateTime}).
 */
export function formatSentAt(iso: IsoDateTime, now: Date = new Date()): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  if (d.toDateString() === now.toDateString()) return CLOCK.format(d);
  return (d.getFullYear() === now.getFullYear() ? DAY_CLOCK : YEAR_DAY_CLOCK).format(d);
}

/** "account_health_changed" -> "Account health changed". */
export function humanize(snake: string): string {
  const s = snake.replace(/_/g, " ").trim();
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** Percentage of `part` in `whole`, guarding division by zero. */
export function share(part: number, whole: number): number {
  return whole > 0 ? Math.min(1, Math.max(0, part / whole)) : 0;
}
