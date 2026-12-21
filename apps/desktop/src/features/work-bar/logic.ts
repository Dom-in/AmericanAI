/** What the background work bar shows, worked out from data the app already has. */
import type { IsoDateTime } from "@/lib/api";
import type { ScheduleCalendar } from "@/lib/api-automations";

/** How far ahead the bar looks for the next scheduled run or wake. */
export const LOOK_AHEAD_MS = 24 * 3600 * 1000;

/** The earliest fire time after `now` of any schedule or wake timer, or `null`. */
export function nextScheduled(calendar: ScheduleCalendar | undefined, now: Date): IsoDateTime | null {
  let best: { at: IsoDateTime; ms: number } | null = null;
  for (const s of calendar?.schedules ?? []) {
    for (const at of s.occurrences) {
      const ms = new Date(at).getTime();
      if (Number.isNaN(ms) || ms <= now.getTime()) continue;
      if (!best || ms < best.ms) best = { at, ms };
    }
  }
  return best?.at ?? null;
}

/**
 * Runs in flight: employees at work plus chat replies being written. Zero hides the bar, also
 * while the emergency stop is engaged (the title bar says so) or its state is not known yet.
 */
export function runningCount(working: number | undefined, generating: number, stopEngaged: boolean | undefined): number {
  if (stopEngaged !== false) return 0;
  return Math.max(0, working ?? 0) + Math.max(0, generating);
}
