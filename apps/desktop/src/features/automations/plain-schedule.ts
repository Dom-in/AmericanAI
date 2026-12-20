/**
 * The "Describe a schedule" dialog without its JSX: the form behind the time
 * picker, the schedule in words, and what went wrong with a sentence. The
 * backend reads the sentence and computes every time and figure shown.
 */
import { WEEKDAYS, type PhraseProblem, type ScheduledTaskPreview, type ScheduleSpec, type Weekday } from "@/lib/api-plain-schedule";
import { previewView } from "@/lib/cost";
import { formatUsd } from "@/lib/format";
import { getLocale, plural, t } from "@/lib/i18n";

export const REPEATS = ["daily_at", "weekdays", "weekly", "monthly", "every_hours", "every_minutes"] as const;
export type Repeat = (typeof REPEATS)[number];

export interface WhenForm {
  repeat: Repeat;
  /** `HH:MM`, for everything but the intervals. */
  time: string;
  days: Weekday[];
  /** Day of the month, 1 to 28 (later days do not exist in every month). */
  monthDay: number;
  /** Hours or minutes between runs. */
  every: number;
}

export const emptyWhen = (): WhenForm => ({ repeat: "daily_at", time: "09:00", days: ["mon"], monthDay: 1, every: 1 });

/** Same bounds as the engine (`Schedule::compile`). */
const MAX_EVERY = { every_hours: 168, every_minutes: 1440 } as const;

/** `m h D * *`, the only cron form a sentence or this form produces. */
const MONTHLY = /^(\d{1,2}) (\d{1,2}) (\d{1,2}) \* \*$/;

function monthly(expression: string): { time: string; day: number } | null {
  const m = MONTHLY.exec(expression);
  return m ? { time: `${m[2]!.padStart(2, "0")}:${m[1]!.padStart(2, "0")}`, day: Number(m[3]) } : null;
}

export function whenFromSpec(spec: ScheduleSpec): WhenForm {
  const form = emptyWhen();
  switch (spec.kind) {
    case "daily_at":
    case "weekdays":
      return { ...form, repeat: spec.kind, time: spec.time };
    case "weekly":
      return { ...form, repeat: "weekly", time: spec.time, days: spec.days };
    case "every_hours":
      return { ...form, repeat: spec.kind, every: spec.hours };
    case "every_minutes":
      return { ...form, repeat: spec.kind, every: spec.minutes };
    case "cron": {
      const m = monthly(spec.expression);
      return m ? { ...form, repeat: "monthly", time: m.time, monthDay: m.day } : form;
    }
  }
}

/** The schedule the form describes, or null while it is incomplete. */
export function specFromWhen(f: WhenForm): ScheduleSpec | null {
  if (f.repeat === "every_hours" || f.repeat === "every_minutes") {
    if (!Number.isInteger(f.every) || f.every < 1 || f.every > MAX_EVERY[f.repeat]) return null;
    return f.repeat === "every_hours" ? { kind: f.repeat, hours: f.every } : { kind: f.repeat, minutes: f.every };
  }
  const time = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(f.time);
  if (!time) return null;
  if (f.repeat === "weekly") return f.days.length > 0 ? { kind: "weekly", days: WEEKDAYS.filter((d) => f.days.includes(d)), time: f.time } : null;
  if (f.repeat === "monthly") {
    if (!Number.isInteger(f.monthDay) || f.monthDay < 1 || f.monthDay > 28) return null;
    return { kind: "cron", expression: `${Number(time[2])} ${Number(time[1])} ${f.monthDay} * *` };
  }
  return { kind: f.repeat, time: f.time };
}

/** A weekday in the app's language. 1 January 2024 was a Monday. */
export function weekdayName(day: Weekday, style: "long" | "short" = "long"): string {
  return new Intl.DateTimeFormat(getLocale(), { weekday: style, timeZone: "UTC" }).format(new Date(Date.UTC(2024, 0, 1 + WEEKDAYS.indexOf(day))));
}

/** "Monday to Friday at 09:00". */
export function whenText(spec: ScheduleSpec): string {
  switch (spec.kind) {
    case "daily_at":
      return t("plainSchedule.daily", { time: spec.time });
    case "weekdays":
      return t("plainSchedule.weekdays", { time: spec.time });
    case "weekly":
      return t("plainSchedule.weekly", { days: new Intl.ListFormat(getLocale(), { type: "conjunction" }).format(spec.days.map((d) => weekdayName(d))), time: spec.time });
    case "every_hours":
      return plural("plainSchedule.hours", spec.hours);
    case "every_minutes":
      return plural("plainSchedule.minutes", spec.minutes);
    case "cron": {
      const m = monthly(spec.expression);
      return m ? t("plainSchedule.monthly", { day: m.day, time: m.time }) : spec.expression;
    }
  }
}

/** "Monday 21 December, 09:00", in the app's language and the owner's zone. */
export function runTime(iso: string): string {
  return new Intl.DateTimeFormat(getLocale(), { weekday: "long", day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" }).format(new Date(iso));
}

export function problemText(p: PhraseProblem): string {
  return t(`plainSchedule.problem.${p.kind}`, "text" in p ? { text: p.text } : {});
}

/** Estimated cost in words: one run, then a month when there is history for it. */
export function costLines(p: ScheduledTaskPreview): { run: string; month: string; basis: string } {
  const view = previewView(p.cost);
  const runs = plural("plainSchedule.runsPerMonth", p.runs_per_month);
  const range = (low: string, high: string) => (low === high ? low : t("taskCost.range", { low, high }));
  return {
    run: view.hasFigure ? t("plainSchedule.perRun", { amount: view.estimate }) : (view.noModel ?? view.estimate),
    month: p.month && view.hasFigure ? t("plainSchedule.perMonth", { amount: range(formatUsd(p.month.low_usd), formatUsd(p.month.high_usd)), runs }) : runs,
    basis: view.basis,
  };
}
