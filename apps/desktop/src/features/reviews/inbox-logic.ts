/** Pure helpers for the review inbox: reason texts and batched comments. */
import { formatList, formatNumber, t } from "@/lib/i18n";
import type { RiskReason } from "@/lib/api-review-inbox";

/** One review comment, on a file or (path null) on the work as a whole. */
export interface ReviewComment {
  path: string | null;
  text: string;
}

/** The sentence that says why a reason added its points. */
export function reasonText(reason: RiskReason): string {
  const points = formatNumber(reason.points);
  switch (reason.factor) {
    case "risk_class":
      return t("reviewInbox.reason.risk_class", { level: t(`reviewInbox.level.${reason.level}`), points });
    case "sensitive_paths":
      return t(`reviewInbox.reason.sensitive_${reason.kind}`, { paths: formatList(reason.paths), points });
    case "deletes":
    case "files_touched":
    case "contradicted_claims":
    case "unconfirmed_calls":
      return t(`reviewInbox.reason.${reason.factor}`, { count: formatNumber(reason.count), points });
    case "lines_changed":
      return t("reviewInbox.reason.lines_changed", { lines: formatNumber(reason.lines), points });
    case "size_unknown":
      return t("reviewInbox.reason.size_unknown", { files: formatNumber(reason.files) });
    default:
      return t(`reviewInbox.reason.${reason.factor}`, { points });
  }
}

/** Comments with text, trimmed, in the order they were written. */
export function cleanComments(comments: readonly ReviewComment[]): ReviewComment[] {
  return comments.map((c) => ({ path: c.path, text: c.text.trim() })).filter((c) => c.text.length > 0);
}

/**
 * The single follow-up sent back to the employee: the owner's own words first,
 * then every comment, file comments labelled with their path.
 */
export function composeFeedback(feedback: string, comments: readonly ReviewComment[]): string {
  const own = feedback.trim();
  const lines = cleanComments(comments).map((c) => (c.path ? `- ${c.path}: ${c.text}` : `- ${c.text}`));
  if (lines.length === 0) return own;
  const heading = t("reviewInbox.feedbackHeading", { count: formatNumber(lines.length) });
  return [own, `${heading}\n${lines.join("\n")}`].filter(Boolean).join("\n\n");
}
