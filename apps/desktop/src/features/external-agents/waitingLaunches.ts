/** Questions of outside AI apps that wait for the owner before they start (aai-extagent policy.rs). */
import { useQuery } from "@tanstack/react-query";
import type { Task } from "@/lib/api";
import { extAgentsApi, type ExtAgentView, type ExtApproval } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";

/** Under "approvals": whatever refreshes those refreshes these too. */
export const LAUNCH_QUESTIONS_KEY = [...queryKeys.approvals, "launches"] as const;

export const useLaunchQuestions = () => useQuery({ queryKey: LAUNCH_QUESTIONS_KEY, queryFn: extAgentsApi.approvals });

/** First uses the owner said no to: they hold until the owner is asked again. */
export const useRefusedLaunches = () => useQuery({ queryKey: [...queryKeys.approvals, "refused"], queryFn: extAgentsApi.refusals });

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

/** aai-extagent spec.rs CUSTOM_CLI_WARNING and API_KEY_EXPOSURE_WARNING, by how they begin. */
const UNKNOWN_PROGRAM = "This is not a known vendor CLI";
const KEY_EXPOSED = "In API-key mode the key is in the CLI's environment.";

/** A warning about an app as the owner reads it; one that is new here stays as it came. */
export type LaunchWarning = "launchOutside" | "launchLimited" | "launchUnknown" | "keyExposure";

export function knownWarning(w: string): LaunchWarning | null {
  if (w.startsWith(UNKNOWN_PROGRAM)) return "launchUnknown";
  return w.startsWith(KEY_EXPOSED) ? "keyExposure" : null;
}

/**
 * What the owner has to know before a yes, from the question itself and from the app as it is
 * set up now: a single start's question does not repeat the warnings.
 */
export function launchWarnings(q: Pick<ExtApproval, "scope" | "reason">, app?: Pick<ExtAgentView, "file_work" | "warnings">): LaunchWarning[] {
  const kind = launchKind(q);
  const limited = kind === "once" ? app?.file_work === "limited" : q.reason.includes("in the task's folder only.");
  const has = (w: string) => q.reason.includes(w) || Boolean(app?.warnings.some((x) => x.startsWith(w)));
  return [
    // An answer in chat has no tools, so there is nothing of the kind to say.
    ...(kind === "chat" ? [] : [limited ? ("launchLimited" as const) : ("launchOutside" as const)]),
    ...(has(UNKNOWN_PROGRAM) ? (["launchUnknown"] as const) : []),
    ...(has(KEY_EXPOSED) ? (["keyExposure"] as const) : []),
  ];
}
