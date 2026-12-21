/** Decisions of the repository Actions section, without React. */
import type { Tone } from "@/components/ui";
import type { RepoActionDraft, RepoActionKind, RepoActionRun, RepoActionView, RepoWorkFolder } from "@/lib/api-repo-actions";

export const KINDS: readonly RepoActionKind[] = ["test", "build", "server", "setup", "other"];

export function emptyDraft(kind: RepoActionKind = "test"): RepoActionDraft {
  return { kind, name: "", command: "", working_directory: null, timeout_secs: null };
}

/** The editable part of a stored action. */
export function draftOf(a: RepoActionDraft): RepoActionDraft {
  return { kind: a.kind, name: a.name, command: a.command, working_directory: a.working_directory, timeout_secs: a.timeout_secs };
}

/** i18n key of how a run ended. A server that ends is not a success or failure of a check. */
export function statusKey(run: RepoActionRun): string {
  if (run.kind === "server" && run.status === "passed") return "repoActions.status.ended";
  return `repoActions.status.${run.status}`;
}

export function statusTone(run: RepoActionRun): Tone {
  switch (run.status) {
    case "running":
      return "accent";
    case "passed":
      return run.kind === "server" ? "neutral" : "ok";
    case "failed":
    case "not_started":
      return "danger";
    case "timed_out":
    case "interrupted":
      return "warn";
    case "stopped":
      return "neutral";
  }
}

/** The run of this action in progress in the chosen folder (`null` = the repository's own). */
export function runningIn(runs: readonly RepoActionRun[], actionId: string, taskId: string | null): RepoActionRun | null {
  return runs.find((r) => r.status === "running" && r.action_id === actionId && r.task_id === taskId) ?? null;
}

/** The criteria a run can be proof for; `null` when it cannot be proof at all. */
export function proofChoices(run: RepoActionRun, folders: readonly RepoWorkFolder[]): string[] | null {
  if (run.status !== "passed" || run.task_id === null || run.kind === "setup" || run.kind === "server") return null;
  const criteria = folders.find((f) => f.task_id === run.task_id)?.criteria ?? [];
  return criteria.length > 0 ? criteria : null;
}

/** The setup script, when its current text has not finished in this task's folder yet (among the recent runs). */
export function setupMissing(actions: readonly RepoActionView[], runs: readonly RepoActionRun[], taskId: string | null): RepoActionView | null {
  const setup = actions.find((a) => a.kind === "setup");
  if (!setup || taskId === null) return null;
  const done = runs.some((r) => r.kind === "setup" && r.task_id === taskId && r.sha256 === setup.sha256 && (r.status === "passed" || r.status === "running"));
  return done ? null : setup;
}

/** Whole seconds between start and end. */
export function seconds(run: RepoActionRun): number | null {
  if (!run.finished_at) return null;
  return Math.max(0, Math.round((Date.parse(run.finished_at) - Date.parse(run.started_at)) / 1000));
}
