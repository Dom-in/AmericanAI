/** What the top of the Backups page says, from the real list and history. No JSX; tested in `overview.test.ts`. */
import type { BackupEntry, BackupRecord } from "@/lib/api-backups";

export interface BackupOverview {
  /** The newest backup of the owner's data made by them or by the schedule, or `null`. */
  latest: BackupEntry | null;
  /** The last attempt, when it failed and nothing newer was made since. */
  failure: BackupRecord | null;
}

/** Newest first by the time it was made. */
export function newestFirst(backups: readonly BackupEntry[]): BackupEntry[] {
  return [...backups].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
}

/**
 * Copies taken automatically before a restore or an update are not counted as "your last backup":
 * they hold the data that was about to be replaced.
 */
export function backupOverview(backups: readonly BackupEntry[], history: readonly BackupRecord[]): BackupOverview {
  const latest = newestFirst(backups).find((b) => b.kind === "manual" || b.kind === "scheduled") ?? null;
  const last = [...history].sort((a, b) => Date.parse(b.finished_at) - Date.parse(a.finished_at))[0] ?? null;
  const superseded = last !== null && latest !== null && Date.parse(latest.created_at) > Date.parse(last.finished_at);
  return { latest, failure: last?.status === "failed" && !superseded ? last : null };
}
