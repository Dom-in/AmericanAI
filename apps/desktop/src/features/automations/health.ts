import type { AutomationHealth } from "@/lib/api-automations";

/** Failed runs in a row after which the card says "Failing repeatedly". */
export const REPEATED_FAILURES = 3;
/** Longest reason shown on the card; the full text is in the run history. */
export const REASON_MAX = 140;

export interface HealthLine {
  lastSuccessAt: string | null;
  lastFailureAt: string | null;
  /** First line of the stored error, shortened; `null` when none was stored. */
  reason: string | null;
  failingRepeatedly: boolean;
  streak: number;
}

/** The first non-empty line of an error, cut to `max` characters with an ellipsis. */
export function shortReason(error: string | null | undefined, max = REASON_MAX): string | null {
  const line = (error ?? "")
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l.length > 0);
  if (!line) return null;
  const chars = Array.from(line);
  return chars.length > max ? `${chars.slice(0, max - 1).join("")}…` : line;
}

/**
 * What the automation card shows about health. A failure older than the last
 * success is still shown (it is history), but only a streak counts as repeated.
 */
export function healthLine(h: AutomationHealth | undefined): HealthLine | null {
  if (!h || (!h.last_success_at && !h.last_failure_at)) return null;
  return {
    lastSuccessAt: h.last_success_at,
    lastFailureAt: h.last_failure_at,
    reason: h.last_failure_at ? shortReason(h.last_error) : null,
    failingRepeatedly: h.failure_streak >= REPEATED_FAILURES,
    streak: h.failure_streak,
  };
}
