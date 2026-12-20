/** How long a decision has waited, from its record. Display only: nothing here decides anything. */
import { UNKNOWN, formatClock, formatRelative } from "@/lib/format";
import { formatDate, t } from "@/lib/i18n";
import type { IsoDateTime } from "@/lib/api";

/** A decision that has waited this long is marked in the list. */
export const LONG_WAIT_MS = 4 * 3_600_000;

/** "14:05" today, otherwise the day as well: "Dec 18, 14:05". */
export function sinceWhen(since: IsoDateTime, now: Date): string {
  const then = new Date(since);
  if (Number.isNaN(then.getTime())) return UNKNOWN;
  if (then.toDateString() === now.toDateString()) return formatClock(since);
  const year = then.getFullYear() === now.getFullYear() ? undefined : "numeric";
  return formatDate(then, { year, month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/** "Waiting since 14:05 (3 h ago)". After a week the date alone says it, as does `short`. */
export function waitingText(since: IsoDateTime, now: Date, short = false): string {
  const when = sinceWhen(since, now);
  const waited = now.getTime() - new Date(since).getTime();
  if (short || !(waited >= 0 && waited < 7 * 86_400_000)) return t("staleApprovals.since", { when });
  return t("staleApprovals.sinceAgo", { when, ago: formatRelative(since, now) });
}

export function isLongWait(since: IsoDateTime, now: Date): boolean {
  return now.getTime() - new Date(since).getTime() >= LONG_WAIT_MS;
}
