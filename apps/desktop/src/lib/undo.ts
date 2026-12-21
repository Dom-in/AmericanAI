/**
 * Undo presentation: change and restore labels, and what a restore did.
 * No JSX; unit tested in `undo.test.ts`.
 */
import type { ChangeKind, FileChange, RestoreOutcome, RestoreRecord, SeenFile } from "./api-undo";
import { t } from "./i18n";
import type { WorkTone as Tone } from "./work";

export const CHANGE_TONE: Record<ChangeKind, Tone> = { created: "ok", modified: "accent", deleted: "danger", unchanged: "neutral" };
export const OUTCOME_TONE: Record<RestoreOutcome, Tone> = { restored: "ok", removed: "ok", already_restored: "neutral", conflict: "warn", failed: "danger" };

export const changeLabel = (k: ChangeKind) => t(`undo.change.${k}`);
export const outcomeLabel = (o: RestoreOutcome) => t(`undo.outcome.${o}`);

/** Work without a project keeps its files in a folder named after the company's id; that name tells the owner nothing. */
const ID_FOLDER = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}[\\/]/;
export const shownPath = (relPath: string) => relPath.replace(ID_FOLDER, "");
/** The line-by-line view with the same shortened names in its two header lines. */
export function shownDiff(unified: string): string {
  const hunk = unified.indexOf("\n@@");
  const body = hunk < 0 ? unified.length : hunk;
  return unified.slice(0, body).replace(/^(--- a\/|\+\+\+ b\/)(.*)$/gm, (_, mark: string, path: string) => mark + shownPath(path)) + unified.slice(body);
}

/** The run's files as they are on screen now, to send with a restore of the whole run. */
export const seenFiles = (files: readonly FileChange[]): SeenFile[] => files.map((f) => ({ path: f.file.path, after: f.file.after }));

/** Whether the run left the same files in the same state as when the owner looked. Putting files back does not count as a change. */
export function sameFiles(seen: readonly SeenFile[], now: readonly SeenFile[]): boolean {
  const mark = (f: SeenFile) => JSON.stringify([f.path, f.after.state, f.after.state === "present" ? f.after.hash : null]);
  const known = new Set(seen.map(mark));
  return seen.length === now.length && now.every((f) => known.has(mark(f)));
}

/** Why there is no line-by-line view (aai-undo changes.rs `diff_of`). */
export const noDiffText = (reason: string) => t(reason === "binary file" ? "undo.noDiff.binary" : "undo.noDiff.large");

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
