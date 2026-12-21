/**
 * Backups presentation: labels, the words of the restore confirmation and
 * input checks. No JSX; unit tested in `backups.test.ts`.
 */
import type { WorkTone as Tone } from "./work";
import type { BackupKind, RestorePlan, SchemaCompatibility, SecretReference } from "./api-backups";
import { formatBytes } from "./format";
import { t, tr, plural as tp, localizeTable } from "@/lib/i18n";

export const BACKUP_KIND: Record<BackupKind, { label: string; hint: string }> = {
  manual: { label: "Made by you", hint: "Created with Back up now." },
  scheduled: { label: "Scheduled", hint: "Created by the backup schedule." },
  safety: { label: "Safety copy", hint: "Taken automatically before a restore replaced your data." },
  pre_migration: { label: "Before update", hint: "Taken automatically before a new version updated the database format." },
};

export const ATTEMPT_STATUS: Record<"completed" | "failed" | "cancelled", { label: string; tone: Tone }> = {
  completed: { label: "Completed", tone: "ok" },
  failed: { label: "Failed", tone: "danger" },
  cancelled: { label: "Cancelled", tone: "neutral" },
};

/** What the owner types to confirm a restore. */
export const RESTORE_CONFIRM_WORD = "RESTORE";

export function restoreConfirmed(typed: string): boolean {
  return typed.trim() === RESTORE_CONFIRM_WORD;
}

/** Why a passphrase for a new encrypted backup is not acceptable, or null. Empty means "no encryption". */
export function passphraseProblem(passphrase: string, repeat: string, minChars: number): string | null {
  if (passphrase === "" && repeat === "") return null;
  if ([...passphrase].length < minChars) return t("backups.useAtLeast", { count: minChars });
  if (passphrase !== repeat) return t("backups.entriesDiffer");
  return null;
}

/**
 * Why a folder path typed by the owner cannot be used, or null. The backend
 * checks again (the folder must exist and be outside the data folder).
 */
export function folderPathProblem(path: string): string | null {
  const p = path.trim();
  if (p === "") return t("backups.enterFolder");
  if (!/^[A-Za-z]:[\\/]/.test(p) && !/^\\\\[^\\]+\\[^\\]+/.test(p)) return t("backups.enterFullPath", { example1: "D:\\Backups", example2: "\\\\server\\share\\backups" });
  return null;
}

/** Why a backup file path typed by the owner cannot be used, or null. */
export function archivePathProblem(path: string): string | null {
  const folder = folderPathProblem(path);
  if (folder) return folder === t("backups.enterFolder") ? t("backups.enterFile") : folder;
  if (!/\.aaibak$/i.test(path.trim())) return t("backups.endsInAaibak");
  return null;
}

export function describeCompatibility(c: SchemaCompatibility): string {
  switch (c.status) {
    case "same":
      return t("backups.compat.current");
    case "older_migratable":
      return tp("backups.compat.older", c.pending.length);
    case "newer_than_app":
      return t("backups.compat.newer");
    case "incompatible":
      return t("backups.compat.incompatible", { reason: c.reason });
  }
}

/** A folder of the app's data by the name the owner knows it by; one with no name here as it is on disk. */
export function folderName(name: string): string {
  return tr(`backups.folder.${name.replace(/^\./, "")}`, name);
}

/** "database", "root:workspaces" → readable names. */
export function replacedLabel(label: string): string {
  if (label === "database") return t("backups.replaced.database");
  if (label.startsWith("root:")) {
    const name = label.slice(5);
    return name === "workspaces" ? t("backups.replaced.workspaces") : t("backups.replaced.folder", { name: folderName(name) });
  }
  return label;
}

/** Credentials the restored data refers to, by the name the owner recognises. */
export function secretLabel(s: SecretReference): string {
  return s.label ?? s.provider ?? s.reference;
}

/** The plain statements of what a restore replaces, for the confirmation. */
export function restoreConsequences(plan: RestorePlan): string[] {
  const lines: string[] = [];
  const db = plan.database;
  lines.push(
    db.exists
      ? t("backups.cons.database", { current: formatBytes(db.current_bytes), incoming: formatBytes(db.incoming_bytes) })
      : t("backups.cons.noDatabase", { incoming: formatBytes(db.incoming_bytes) }),
  );
  for (const r of plan.roots) {
    lines.push(
      t("backups.cons.folder", { name: folderName(r.name), now: tp("backups.nFiles", r.current_files), currentSize: formatBytes(r.current_bytes), incoming: tp("backups.nFiles", r.incoming_files), incomingSize: formatBytes(r.incoming_bytes) }) +
        (r.excluded_patterns.length > 0 ? " " + t("backups.cons.excluded", { names: r.excluded_patterns.join(", ") }) : ""),
    );
  }
  for (const name of plan.roots_left_untouched) lines.push(t("backups.cons.untouched", { name: folderName(name) }));
  lines.push(t("backups.cons.safety"));
  lines.push(t("backups.cons.restart"));
  if (plan.secret_refs.length > 0) {
    lines.push(t("backups.cons.keys", { keys: plan.secret_refs.map(secretLabel).join(", ") }));
  }
  return lines;
}

localizeTable(BACKUP_KIND, "backups.kind", ["label", "hint"]);
localizeTable(ATTEMPT_STATUS, "backups.status", ["label"]);
