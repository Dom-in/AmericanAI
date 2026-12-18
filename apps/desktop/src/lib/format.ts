/** Pure display formatters. No value is ever invented: unknown inputs render as an explicit "unknown" marker. */
import type { InfoSource, IsoDateTime, Pricing } from "./api";

export const UNKNOWN = "—";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
export { plural };

// Intl formatters are costly to build and `toLocale*String` builds one per call.
// Long lists format thousands of values per render, so each one is built once.
const INT = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const USD_2 = new Intl.NumberFormat("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const DAY_THIS_YEAR = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });
const DAY_WITH_YEAR = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", year: "numeric" });
const DATE_TIME = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit", second: "2-digit" });
const CLOCK = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });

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
  const render = (index: number): string => {
    const value = n / (units[index]?.[0] ?? 1);
    return Math.abs(value) >= 100 ? value.toFixed(0) : value.toFixed(1).replace(/\.0$/, "");
  };
  let text = render(i);
  // Rounding can carry into the next unit (999_950 would print as "1000K").
  if (Math.abs(Number(text)) >= 1000 && i < units.length - 1) {
    i += 1;
    text = render(i);
  }
  return `${text}${units[i]?.[1] ?? ""}`;
}

/** Token counts reported by a provider; `null` means it reported nothing. */
export function formatTokens(n: number | null | undefined): string {
  return n == null ? UNKNOWN : formatCompact(n);
}

/**
 * US dollars. Small amounts keep enough precision to be meaningful:
 * 0 -> "$0.00", 0.00042 -> "$0.00042", 0.0421 -> "$0.0421", 12.5 -> "$12.50".
 */
export function formatUsd(amount: number): string {
  if (amount === 0) return "$0.00";
  const abs = Math.abs(amount);
  const sign = amount < 0 ? "-" : "";
  if (abs >= 1) return `${sign}$${USD_2.format(abs)}`;
  if (abs >= 0.01) return `${sign}$${abs.toFixed(4).replace(/0{1,2}$/, "")}`;
  // Below a cent: two significant digits.
  const digits = Math.min(8, Math.max(2, 1 - Math.floor(Math.log10(abs))));
  return `${sign}$${abs.toFixed(digits)}`;
}

/** Cost of one request; `null` means the cost is unknown, which is not the same as free. */
export function formatCost(cost: number | null | undefined): string {
  return cost == null ? "cost unknown" : formatUsd(cost);
}

/** 840 -> "840 ms", 2340 -> "2.3 s", 75_000 -> "1 min 15 s". */
export function formatLatency(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const m = Math.floor(seconds / 60);
  const s = Math.round(seconds - m * 60);
  return s === 0 ? `${m} min` : `${m} min ${s} s`;
}

/** Binary sizes as Windows shows them: 2_019_393_189 -> "1.88 GB". */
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
  return `${value >= 100 ? value.toFixed(0) : value >= 10 ? value.toFixed(1) : value.toFixed(2)} ${units[i]}`;
}

/** Context windows: 8192 -> "8.2K", 200_000 -> "200K", 1_048_576 -> "1M". */
export function formatContext(tokens: number | null | undefined): string {
  return tokens == null ? UNKNOWN : formatCompact(tokens);
}

export const PRICING_SOURCE_LABEL: Record<InfoSource, string> = {
  provider: "provider-reported",
  user: "set by you",
  local: "local, no per-token charge",
  unknown: "unknown",
};

/** "$3 / $15 per MTok", or "Free" when both rates are zero. */
export function formatPricing(pricing: Pricing | null): string {
  if (!pricing) return "Unknown";
  if (pricing.input_per_mtok === 0 && pricing.output_per_mtok === 0) return "Free";
  const rate = (v: number) => `$${Number(v.toFixed(4)).toString()}`;
  return `${rate(pricing.input_per_mtok)} / ${rate(pricing.output_per_mtok)}`;
}

/** Relative time for feeds: "just now", "4 min ago", "3 h ago", "yesterday", then a date. */
export function formatRelative(iso: IsoDateTime | null | undefined, now: Date = new Date()): string {
  if (!iso) return "never";
  const then = new Date(iso);
  if (Number.isNaN(then.getTime())) return UNKNOWN;
  const seconds = Math.round((now.getTime() - then.getTime()) / 1000);
  if (seconds < 0) return formatUntil(iso, now);
  if (seconds < 45) return "just now";
  if (seconds < 3600) return `${Math.max(1, Math.round(seconds / 60))} min ago`;
  if (seconds < 86_400) return `${Math.round(seconds / 3600)} h ago`;
  if (seconds < 172_800) return "yesterday";
  if (seconds < 7 * 86_400) return `${Math.floor(seconds / 86_400)} days ago`;
  return (then.getFullYear() === now.getFullYear() ? DAY_THIS_YEAR : DAY_WITH_YEAR).format(then);
}

/** Time remaining until a future instant: "in 40 s", "in 12 min", "in 5 h". Past instants return "now". */
export function formatUntil(iso: IsoDateTime, now: Date = new Date()): string {
  const seconds = Math.round((new Date(iso).getTime() - now.getTime()) / 1000);
  if (!(seconds > 0)) return "now";
  if (seconds < 60) return `in ${seconds} s`;
  if (seconds < 3600) return `in ${Math.ceil(seconds / 60)} min`;
  if (seconds < 86_400) return `in ${Math.ceil(seconds / 3600)} h`;
  return `in ${Math.ceil(seconds / 86_400)} days`;
}

export function formatDateTime(iso: IsoDateTime): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  return DATE_TIME.format(d);
}

export function formatClock(iso: IsoDateTime): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return UNKNOWN;
  return CLOCK.format(d);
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
