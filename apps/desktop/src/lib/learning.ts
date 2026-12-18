/** Presentation of lessons and review numbers. Pure, so it is unit tested. */
import type { LessonReviewer, LessonSignal, ReviewStats } from "./api-learning";
import { t, localizeFields } from "@/lib/i18n";

export const SIGNAL_LABEL: Record<LessonSignal, string> = {
  sent_back: "From a send-back",
  accepted: "From accepted work",
  repeated_failure: "From repeated failures",
};
localizeFields(SIGNAL_LABEL, "lib.signal", ["sent_back", "accepted", "repeated_failure"]);

export function reviewerLabel(r: LessonReviewer, names: ReadonlyMap<string, string> = new Map()): string {
  switch (r.kind) {
    case "owner":
      return t("lib.reviewer.you");
    case "system":
      return t("lib.reviewer.system");
    case "employee":
      return names.get(r.id) ?? t("lib.reviewer.manager");
  }
}

/**
 * First-pass acceptance as counts, with the rate only when there is a review
 * to compute it from. Never a percentage of nothing.
 */
export function firstPassText(stats: Pick<ReviewStats, "tasks_reviewed" | "first_pass_accepted" | "first_pass_rate">): string | null {
  if (stats.tasks_reviewed === 0 || stats.first_pass_rate === null) return null;
  const pct = Math.round(stats.first_pass_rate * 100);
  return t("lib.firstPass", { accepted: stats.first_pass_accepted, count: stats.tasks_reviewed, pct });
}
