/**
 * Notification preference editing. Defaults mirror aai-notify
 * `NotifyPrefs::default_for`. No JSX; unit tested in `notify.test.ts`.
 */
import { APPROVAL_KINDS, NOTIFY_KIND_GROUPS, type KindPrefs, type NotifyKind, type NotifyPrefs, type QuietHours } from "./api-notify";

/** Waiting-on-you, problems and critical items toast by default; good news does not. */
export function defaultKind(kind: NotifyKind): KindPrefs {
  const quiet = (NOTIFY_KIND_GROUPS.info as readonly string[]).includes(kind);
  return { toast: !quiet, max_per_hour: 6, coalesce_secs: 120 };
}

export function kindPrefs(prefs: NotifyPrefs, kind: NotifyKind): KindPrefs {
  return prefs.kinds[kind] ?? defaultKind(kind);
}

export function withKindToast(prefs: NotifyPrefs, kind: NotifyKind, toast: boolean): NotifyPrefs {
  return { ...prefs, kinds: { ...prefs.kinds, [kind]: { ...kindPrefs(prefs, kind), toast } } };
}

/**
 * The plain choices at the top of the panel ("Tell me when..."), each a set of kinds. Turning one
 * on or off sets every kind in it; the full list stays one click away for finer control.
 */
export const NOTIFY_CHOICES = {
  approval: APPROVAL_KINDS,
  question: ["question"],
  finished: ["task_completed", "milestone_reached"],
  failed: ["run_failed", "run_blocked", "run_stalled", "task_failed", "task_blocked"],
  spending: ["budget_incident"],
} as const satisfies Record<string, readonly NotifyKind[]>;
export type NotifyChoice = keyof typeof NOTIFY_CHOICES;
export const NOTIFY_CHOICE_ORDER = Object.keys(NOTIFY_CHOICES) as NotifyChoice[];

/** "on" when every kind in the choice notifies, "off" when none does, "mixed" otherwise. */
export function choiceState(prefs: NotifyPrefs, choice: NotifyChoice): "on" | "off" | "mixed" {
  const on = NOTIFY_CHOICES[choice].filter((k) => kindPrefs(prefs, k).toast).length;
  return on === 0 ? "off" : on === NOTIFY_CHOICES[choice].length ? "on" : "mixed";
}

/** Turns every kind in the choice on or off, keeping each kind's limits. */
export function withChoice(prefs: NotifyPrefs, choice: NotifyChoice, toast: boolean): NotifyPrefs {
  return NOTIFY_CHOICES[choice].reduce<NotifyPrefs>((p, k) => withKindToast(p, k, toast), prefs);
}

/** Minutes since midnight of "HH:MM" or "HH:MM:SS"; null when not a time. */
export function minutesOf(time: string): number | null {
  const m = /^(\d{2}):(\d{2})(?::\d{2})?$/.exec(time);
  if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return null;
  return Number(m[1]) * 60 + Number(m[2]);
}

/**
 * Whether the local wall-clock `now` falls in the quiet hours, as aai-notify `QuietHours::contains`
 * decides it: start inclusive, end exclusive, and an end before the start crosses midnight.
 */
export function inQuietHours(q: QuietHours | null, now: Date): boolean {
  if (!q) return false;
  const start = minutesOf(q.start);
  const end = minutesOf(q.end);
  if (start === null || end === null || start === end) return false;
  const at = now.getHours() * 60 + now.getMinutes();
  return start < end ? start <= at && at < end : at >= start || at < end;
}

/** chrono `NaiveTime` ("22:00:00") to an `<input type="time">` value ("22:00"). */
export function timeToInput(time: string): string {
  return /^\d{2}:\d{2}/.exec(time)?.[0] ?? "";
}

/** `<input type="time">` value to chrono `NaiveTime`. Null when not a valid time. */
export function inputToTime(value: string): string | null {
  const m = /^(\d{2}):(\d{2})$/.exec(value);
  if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return null;
  return `${value}:00`;
}

/** `DEFAULT_REMIND_HOURS`: the wait before a reminder when reminders are turned on. */
export const DEFAULT_REMIND_HOURS = 4;

export const DEFAULT_QUIET_HOURS: QuietHours = { start: "22:00:00", end: "07:00:00" };

/** The backend refuses quiet hours whose start equals their end. */
export function quietHoursValid(q: QuietHours | null): boolean {
  return q === null || timeToInput(q.start) !== timeToInput(q.end);
}

export function samePrefs(a: NotifyPrefs, b: NotifyPrefs): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}
