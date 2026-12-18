/** Time ranges for usage queries. Starts are local-day aligned so query keys stay stable within a day. */
import type { Bucket } from "./api";
import { localizeFields } from "@/lib/i18n";

export type RangeId = "today" | "7d" | "30d" | "90d";

export interface Range {
  id: RangeId;
  label: string;
  days: number;
  bucket: Bucket;
}

export const RANGES: readonly Range[] = [
  { id: "today", label: "Today", days: 1, bucket: "hour" },
  { id: "7d", label: "7 days", days: 7, bucket: "day" },
  { id: "30d", label: "30 days", days: 30, bucket: "day" },
  { id: "90d", label: "90 days", days: 90, bucket: "day" },
];
for (const r of RANGES) localizeFields(r, `lib.range.${r.id}`, ["label"]);

/** Local midnight `days - 1` days before `now`, as a UTC ISO string. */
export function rangeStart(days: number, now: Date = new Date()): string {
  const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - (days - 1), 0, 0, 0, 0);
  return d.toISOString();
}

/** Minutes east of UTC for the user's clock (JS reports the opposite sign). */
export function utcOffsetMinutes(now: Date = new Date()): number {
  return -now.getTimezoneOffset();
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * Every bucket label in the range, oldest first, in the backend's format
 * (`YYYY-MM-DD` or `YYYY-MM-DDTHH:00`). Used to zero-fill buckets the backend
 * omits because they had no requests.
 */
export function bucketLabels(range: Range, now: Date = new Date()): string[] {
  const labels: string[] = [];
  if (range.bucket === "hour") {
    const day = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
    for (let h = 0; h <= now.getHours(); h += 1) labels.push(`${day}T${pad(h)}:00`);
    return labels;
  }
  for (let i = range.days - 1; i >= 0; i -= 1) {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - i);
    labels.push(`${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`);
  }
  return labels;
}

/** Short axis label for a bucket: "14:00" or "Mar 9". */
export function bucketAxisLabel(bucket: string): string {
  if (bucket.includes("T")) return bucket.slice(11);
  const [y, m, d] = bucket.split("-").map(Number);
  if (!y || !m || !d) return bucket;
  return new Date(y, m - 1, d).toLocaleDateString("en-US", { month: "short", day: "numeric" });
}
