/** Pure helpers for the Updates panel. */
import { formatDate, t } from "@/lib/i18n";
import type { DownloadProgress } from "./api";
import type { UpdateFailure } from "./machine";

/** Whole percent of the download, or null when the server sent no size. */
export function downloadPercent(p: DownloadProgress | null): number | null {
  if (!p || !p.total_bytes || p.total_bytes <= 0) return null;
  return Math.min(100, Math.floor((p.downloaded_bytes / p.total_bytes) * 100));
}

/** "Dec 18, 2026" (in the app's language) from latest.json's `pub_date`, or null if absent or unreadable. */
export function releaseDate(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  return formatDate(d, { day: "numeric", month: "short", year: "numeric" });
}

/** Why a step failed. The updater reports a dropped connection as a failed check, whatever the step: say what happened. */
export function failureReason(f: UpdateFailure): string {
  return f.code === "update.check_failed" ? t("updateBar.connectionFailed") : f.message;
}
