import type { Tone } from "@/components/ui";
import type { TaskMergeStatus, TaskPrState, TaskPullRequest } from "@/lib/api-merged-done";

export const PR_TONE: Record<TaskPrState, Tone> = { open: "warn", merged: "ok", closed: "danger" };

export const PR_STATE_KEY = { open: "mergedDone.stateOpen", merged: "mergedDone.stateMerged", closed: "mergedDone.stateClosed" } as const;

export type MergeMessage = "mergedDone.waiting" | "mergedDone.needsMerge" | "mergedDone.closedHint" | "mergedDone.notRequired" | null;

/** The one sentence that says where the task stands; null when the merge is there. */
export function mergeMessage(s: TaskMergeStatus): MergeMessage {
  if (s.pull_requests.length === 0) return null;
  if (!s.required) return "mergedDone.notRequired";
  if (s.blocking === 0) return null;
  if (!s.pull_requests.some((p) => p.state === "open")) return "mergedDone.closedHint";
  return s.waiting_since ? "mergedDone.waiting" : "mergedDone.needsMerge";
}

/** The address came from the hosting service: only a web address becomes a link. */
export function safePrUrl(pr: TaskPullRequest): string | null {
  return pr.url && /^https:\/\//i.test(pr.url) ? pr.url : null;
}
