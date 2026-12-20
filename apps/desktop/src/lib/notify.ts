/**
 * Notification preference editing. Defaults mirror aai-notify
 * `NotifyPrefs::default_for`. No JSX; unit tested in `notify.test.ts`.
 */
import { NOTIFY_KIND_GROUPS, type KindPrefs, type NotifyKind, type NotifyPrefs, type QuietHours } from "./api-notify";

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
