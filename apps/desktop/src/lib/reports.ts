/** Reports presentation: kinds, periods and how each recorded value is shown. No JSX. */
import type { Cell, RangePreset, ReportKind } from "./api-reports";
import { UNKNOWN, fixed, formatDateTime, formatInt, formatUsd, humanize } from "./format";
import { t, formatNumber, localizeTable, localizeFields } from "@/lib/i18n";
import { columnText } from "./reportText";

export const REPORT_KIND: Record<ReportKind, { label: string; description: string }> = {
  cost: { label: "Cost", description: "AI requests, tokens and cost by account and model, and spend against the monthly limits you set." },
  performance: { label: "Performance", description: "Failures, waiting times and switches to a backup for each AI account, recovery after outages, and incidents." },
  workforce: { label: "Workforce", description: "What each employee and department finished, failed, reworked and spent." },
};

export const REPORT_PERIODS: readonly { value: RangePreset; label: string }[] = [
  { value: "today", label: "Today" },
  { value: "last7_days", label: "Last 7 days" },
  { value: "last30_days", label: "Last 30 days" },
  { value: "last90_days", label: "Last 90 days" },
  { value: "this_month", label: "This month" },
  { value: "last_month", label: "Last month" },
  { value: "all_time", label: "Everything recorded" },
];

/** Seconds as "2d 3h", "4h 5m", "6m 7s", "8.2s". */
export function formatSeconds(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return UNKNOWN;
  const total = Math.round(seconds);
  const d = Math.floor(total / 86_400);
  const h = Math.floor((total % 86_400) / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return seconds < 10 ? `${fixed(seconds, 1)}s` : `${s}s`;
}

/** A recorded value as text. Unknown is the word "unknown", never zero or blank. */
export function formatCell(cell: Cell): string {
  switch (cell.t) {
    case "text":
      return cell.v;
    case "int":
      return formatInt(cell.v);
    case "number":
      return Number.isInteger(cell.v) ? formatInt(cell.v) : formatNumber(cell.v, { maximumFractionDigits: 2 });
    case "money":
      return formatUsd(cell.v);
    case "percent":
      return `${formatNumber(cell.v * 100, { maximumFractionDigits: 1 })}%`;
    case "duration":
      return formatSeconds(cell.v);
    case "bool":
      return cell.v ? t("reports.yes") : t("reports.no");
    case "time":
      return formatDateTime(cell.v);
    case "unknown":
      return t("common.unknown");
  }
}

/** Numbers align right in tables. */
export function isNumericCell(cell: Cell): boolean {
  return cell.t === "int" || cell.t === "number" || cell.t === "money" || cell.t === "percent" || cell.t === "duration";
}

/** "known_cost_usd" -> "Known cost ($)", "p50_latency_ms" -> "P50 latency (ms)". */
export function columnLabel(name: string): string {
  const known = columnText(name);
  if (known !== null) return known;
  const unit = name.match(/_(usd|ms|secs|seconds)$/);
  const base = unit ? name.slice(0, -unit[0].length) : name;
  const suffix = unit ? ` (${unit[1] === "usd" ? "$" : unit[1] === "ms" ? "ms" : "s"})` : "";
  return `${humanize(base)}${suffix}`;
}

localizeTable(REPORT_KIND, "reports.kind", ["label", "description"]);
for (const p of REPORT_PERIODS) localizeFields(p, `reports.period.${p.value}`, ["label"]);
