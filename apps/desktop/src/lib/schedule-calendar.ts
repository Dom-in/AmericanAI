/**
 * Schedule calendar presentation: the range a view covers, fire times grouped by local day,
 * and each schedule's monthly cost in words. Every time and figure comes from the backend
 * (the engine's own schedule code and recorded runs); nothing here computes a fire time.
 * No JSX; unit tested in `schedule-calendar.test.ts`.
 */
import type { CalendarSchedule } from "./api-automations";
import { formatUsd } from "./format";
import { plural, t } from "./i18n";

export type CalendarView = "day" | "week" | "month";

export interface ViewRange {
  /** Local midnight at the start of the first day shown. */
  from: Date;
  /** Local midnight after the last day shown. */
  to: Date;
  /** Local midnight of every day shown, in order. */
  days: Date[];
}

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const addDays = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);

/** The days a view shows around `anchor`. Weeks start on Monday; a month is its calendar days. */
export function viewRange(view: CalendarView, anchor: Date): ViewRange {
  let from: Date;
  let to: Date;
  if (view === "day") {
    from = startOfDay(anchor);
    to = addDays(from, 1);
  } else if (view === "week") {
    const day = startOfDay(anchor);
    from = addDays(day, -((day.getDay() + 6) % 7));
    to = addDays(from, 7);
  } else {
    from = new Date(anchor.getFullYear(), anchor.getMonth(), 1);
    to = new Date(anchor.getFullYear(), anchor.getMonth() + 1, 1);
  }
  const days: Date[] = [];
  for (let d = from; d < to; d = addDays(d, 1)) days.push(d);
  return { from, to, days };
}

/** The anchor one view earlier (`-1`) or later (`1`). */
export function shiftAnchor(view: CalendarView, anchor: Date, step: -1 | 1): Date {
  if (view === "day") return addDays(anchor, step);
  if (view === "week") return addDays(anchor, 7 * step);
  return new Date(anchor.getFullYear(), anchor.getMonth() + step, 1);
}

/** `YYYY-MM-DD` of a local day. */
export function dayKey(d: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

export interface Occurrence {
  at: Date;
  /** Index into the calendar's schedules. */
  schedule: number;
}

/** Fire times grouped by local day (keys from `dayKey`), each day in time order. */
export function byDay(schedules: CalendarSchedule[]): Map<string, Occurrence[]> {
  const out = new Map<string, Occurrence[]>();
  schedules.forEach((s, schedule) => {
    for (const iso of s.occurrences) {
      const at = new Date(iso);
      if (Number.isNaN(at.getTime())) continue;
      const key = dayKey(at);
      const list = out.get(key) ?? [];
      list.push({ at, schedule });
      out.set(key, list);
    }
  });
  for (const list of out.values()) list.sort((a, b) => a.at.getTime() - b.at.getTime() || a.schedule - b.schedule);
  return out;
}

export interface EstimateView {
  /** "$1.20–$4.80 a month", or "No estimate yet". */
  text: string;
  /** Where it comes from, or why there is none. */
  basis: string;
  hasFigure: boolean;
}

const range = (low: number, high: number) => (formatUsd(low) === formatUsd(high) ? formatUsd(low) : t("scheduleCalendar.range", { low: formatUsd(low), high: formatUsd(high) }));

export function estimateView(s: CalendarSchedule): EstimateView {
  const e = s.estimate;
  if (!e) {
    const why = s.no_estimate ?? "no_past_runs";
    return { text: t("scheduleCalendar.noEstimate"), basis: t(`scheduleCalendar.noEstimate.${why}`), hasFigure: false };
  }
  let basis = plural("scheduleCalendar.basis", e.runs, { perRun: range(e.per_run_low_usd, e.per_run_high_usd), month: e.runs_per_month });
  if (e.runs_left_out > 0) basis += ` ${plural("scheduleCalendar.leftOut", e.runs_left_out)}`;
  return { text: t("scheduleCalendar.perMonth", { amount: range(e.monthly_low_usd, e.monthly_high_usd) }), basis, hasFigure: true };
}

/**
 * The owner's typed limit: a positive dollar amount up to 100,000, `null` for empty
 * (no limit), or `"invalid"`.
 */
export function parseLimit(input: string): number | null | "invalid" {
  const s = input.trim().replace(/^\$/, "").replace(",", ".");
  if (s === "") return null;
  if (!/^\d+(\.\d+)?$/.test(s)) return "invalid";
  const n = Number(s);
  return n > 0 && n <= 100_000 ? n : "invalid";
}
