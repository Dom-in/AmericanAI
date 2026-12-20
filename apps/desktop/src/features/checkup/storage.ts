import type { CompactBlocker, StorageReport } from "@/lib/api-checkup";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";

/** Bytes per day as "+1.20 MB a day", "−300 KB a day" or "No change". */
export function formatGrowth(bytesPerDay: number): string {
  const rounded = Math.round(bytesPerDay);
  if (rounded === 0) return t("checkup.storage.noChange");
  const size = formatBytes(Math.abs(rounded));
  return rounded > 0 ? t("checkup.storage.growthUp", { size }) : t("checkup.storage.growthDown", { size });
}

/** One reason compacting has to wait, in the app's language. */
export function blockerText(b: CompactBlocker): string {
  return b.kind === "work" ? t("checkup.storage.blockedWork", { count: b.count }) : t("checkup.storage.blockedChat", { count: b.count });
}

/** Free space inside the database file worth compacting for: at least 10% of it and 1 MB. */
export function worthCompacting(report: StorageReport): boolean {
  const db = report.database;
  if (!db || db.bytes === 0) return false;
  return db.free_bytes >= 1024 * 1024 && db.free_bytes / db.bytes >= 0.1;
}
