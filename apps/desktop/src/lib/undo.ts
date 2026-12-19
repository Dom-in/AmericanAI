/**
 * Undo presentation: change and restore labels, and what a restore did.
 * No JSX; unit tested in `undo.test.ts`.
 */
import type { ChangeKind, FileChange, RestoreOutcome, RestoreRecord } from "./api-undo";
import { t } from "./i18n";
import type { WorkTone as Tone } from "./work";

export const CHANGE_TONE: Record<ChangeKind, Tone> = { created: "ok", modified: "accent", deleted: "danger", unchanged: "neutral" };
export const OUTCOME_TONE: Record<RestoreOutcome, Tone> = { restored: "ok", removed: "ok", already_restored: "neutral", conflict: "warn", failed: "danger" };

export const changeLabel = (k: ChangeKind) => t(`undo.change.${k}`);
export const outcomeLabel = (o: RestoreOutcome) => t(`undo.outcome.${o}`);

/** A file can be restored when the run changed it and it has not been restored since. */
export function canRestore(change: FileChange): boolean {
  return change.kind !== "unchanged" && change.file.restored_at === null;
}

export interface RestoreSummary {
  counts: Partial<Record<RestoreOutcome, number>>;
  /** Files left alone because they changed after the run: a forced restore would overwrite them. */
  conflicts: RestoreRecord[];
  failed: RestoreRecord[];
  tone: Tone;
}

export function summarizeRestore(records: readonly RestoreRecord[]): RestoreSummary {
  const counts: Partial<Record<RestoreOutcome, number>> = {};
  for (const r of records) counts[r.outcome] = (counts[r.outcome] ?? 0) + 1;
  const conflicts = records.filter((r) => r.outcome === "conflict");
  const failed = records.filter((r) => r.outcome === "failed");
  const tone: Tone = failed.length ? "danger" : conflicts.length ? "warn" : "ok";
  return { counts, conflicts, failed, tone };
}

/** One line, e.g. "2 restored, 1 left alone (changed after the run)". */
export function restoreSummaryText(s: RestoreSummary): string {
  const order: RestoreOutcome[] = ["restored", "removed", "already_restored", "conflict", "failed"];
  const parts = order.filter((o) => s.counts[o]).map((o) => t(`undo.count.${o}`, { count: s.counts[o]! }));
  return parts.length ? parts.join(", ") : t("undo.nothingRestored");
}

/** Query-key root for every undo query; invalidated after a restore. */
export const UNDO_KEY = ["undo"] as const;
