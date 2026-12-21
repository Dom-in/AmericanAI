/** Questions of outside AI apps that wait for the owner before they start (aai-extagent policy.rs). */
import { useQuery } from "@tanstack/react-query";
import type { Task } from "@/lib/api";
import { extAgentsApi, type ExtApproval } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";

/** Under "approvals": whatever refreshes those refreshes these too. */
export const LAUNCH_QUESTIONS_KEY = [...queryKeys.approvals, "launches"] as const;

export const useLaunchQuestions = () => useQuery({ queryKey: LAUNCH_QUESTIONS_KEY, queryFn: extAgentsApi.approvals });

export type LaunchKind = "first" | "chat" | "once";

/** `check_chat` and `check_launch` both ask once per company; only their words differ. */
export function launchKind(q: Pick<ExtApproval, "scope" | "reason">): LaunchKind {
  if (q.scope === "launch") return "once";
  return q.reason.startsWith("Let employees of this company ") ? "chat" : "first";
}

/** The questions this task waits for: its reason repeats theirs (aai-app ext_agents/work.rs). */
export function questionsOf(task: Pick<Task, "company" | "status" | "status_reason">, asked: readonly ExtApproval[] | undefined): ExtApproval[] {
  if (task.status !== "waiting") return [];
  return (asked ?? []).filter((q) => q.company_id === task.company && task.status_reason?.message === `Waiting for a person to approve running ${q.spec_id}: ${q.reason}`);
}
