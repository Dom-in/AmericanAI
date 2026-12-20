import { MAX_REVIEW_BACKLOG_LIMIT } from "@/lib/api";

/** The review-backlog limit field: empty is off (null), else a whole number from 1 to the maximum. */
export function parseReviewLimit(text: string): number | null | "invalid" {
  const t = text.trim();
  if (t === "") return null;
  if (!/^\d+$/.test(t)) return "invalid";
  const n = Number(t);
  return n >= 1 && n <= MAX_REVIEW_BACKLOG_LIMIT ? n : "invalid";
}
