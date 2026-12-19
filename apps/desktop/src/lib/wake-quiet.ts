/** Checks and presentation for wake rules and the quiet-run indicator. Pure, so it is unit tested. */
import type { IsoDateTime } from "./api";
import type { QuietLevel, QuietThresholds, WakeRules } from "./api-pauses";

/** aai-org `wake` bounds. */
export const WAKE_INTERVAL_MINUTES = { min: 5, max: 1440 } as const;
export const MAX_COOLDOWN_SECONDS = 86_400;
export const CONCURRENT_RUNS = { min: 1, max: 8 } as const;
/** aai-org `MAX_QUIET_MINUTES`. */
export const MAX_QUIET_MINUTES = 1440;

const whole = (n: number, min: number, max: number) => Number.isInteger(n) && n >= min && n <= max;

/** The same bounds the backend enforces; true when the rules would be accepted. */
export function wakeRulesValid(r: WakeRules): boolean {
  return whole(r.timer_interval_minutes, WAKE_INTERVAL_MINUTES.min, WAKE_INTERVAL_MINUTES.max) && whole(r.cooldown_seconds, 0, MAX_COOLDOWN_SECONDS) && whole(r.max_concurrent_runs, CONCURRENT_RUNS.min, CONCURRENT_RUNS.max);
}

/** `1 <= amber < red <= 1440`, whole minutes. */
export function quietThresholdsValid(t: QuietThresholds): boolean {
  return whole(t.amber_minutes, 1, MAX_QUIET_MINUTES) && whole(t.red_minutes, 1, MAX_QUIET_MINUTES) && t.amber_minutes < t.red_minutes;
}

/** Whole minutes since the last progress; a time in the future counts as now. */
export function quietMinutes(lastProgress: IsoDateTime, now: number): number {
  const ms = now - Date.parse(lastProgress);
  return ms > 0 ? Math.floor(ms / 60_000) : 0;
}

/** Same rule as aai-org `QuietThresholds::classify`: a threshold is reached at exactly N minutes. */
export function quietLevel(t: QuietThresholds, lastProgress: IsoDateTime, now: number): QuietLevel {
  const minutes = quietMinutes(lastProgress, now);
  if (minutes >= t.red_minutes) return "red";
  if (minutes >= t.amber_minutes) return "amber";
  return "normal";
}
