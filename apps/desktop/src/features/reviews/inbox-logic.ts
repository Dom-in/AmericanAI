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
    case "outside_agent":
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

/** The inbox's tabs: everything, held tool calls, handed-in work, and recently decided approvals. */
export type InboxTab = "all" | "approvals" | "work" | "decided";

/** The items a tab shows, in the inbox's rank order. "decided" is a separate list. */
export function filterInbox<T extends { kind: "tool_approval" | "work_review" }>(items: readonly T[], tab: InboxTab): T[] {
  if (tab === "approvals") return items.filter((i) => i.kind === "tool_approval");
  if (tab === "work") return items.filter((i) => i.kind === "work_review");
  if (tab === "decided") return [];
  return [...items];
}

/**
 * The selected item. When it is gone (decided, or filtered out), the item now at the
 * position it had is selected, so deciding moves on to the next one; else the last item.
 */
export function keepSelection<T extends { key: string }>(items: readonly T[], selected: string | null, lastIndex: number): T | null {
  if (items.length === 0) return null;
  const found = selected === null ? undefined : items.find((i) => i.key === selected);
  if (found) return found;
  if (selected === null) return items[0] ?? null;
  return items[Math.min(lastIndex, items.length - 1)] ?? null;
}
