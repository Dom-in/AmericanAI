/** Puts a recorded run status into one plain line, with the next step for the owner. */
import type { Tone } from "@/components/ui";
import type { KeepGoingBlock, RunReason, RunStatusLine } from "@/lib/api-run-status";
import { formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";

/** Stopped because a person chose it: worth saying, not an alarm. */
const CHOSEN: readonly RunReason[] = ["owner_pause", "emergency_stop", "stopped_by_owner", "rewound", "task_closed", "paused"];

export function toneOf(line: RunStatusLine): Tone {
  switch (line.phase) {
    case "working":
      return "accent";
    case "done":
      return "ok";
    case "waiting":
      return "warn";
    case "stopped":
      return CHOSEN.includes(line.reason) ? "neutral" : "danger";
  }
}

/** Held by a question to the owner: it needs an answer, not an approval. */
const asksOwner = (line: RunStatusLine) => line.reason === "approval" && (line.approval_id?.startsWith("question:") ?? false);

export const sentence = (line: RunStatusLine) => (asksOwner(line) ? t("questions.needTitle", { name: line.employee_name }) : t(`runStatus.line.${line.reason}`, { name: line.employee_name, steps: line.steps }));

/** What to know or do next: what blocks the work first, then advice. */
export function hints(line: RunStatusLine): string[] {
  const out: string[] = [];
  if (line.blocked_by && !(line.blocked_by === "approval" && asksOwner(line))) out.push(t(`runStatus.block.${line.blocked_by}`, { name: line.employee_name }));
  else if (line.keep_going && line.reason === "blocker") out.push(t("runStatus.hint.blocker"));
  if (line.retry_at) out.push(t("runStatus.hint.retryAt", { time: formatDateTime(line.retry_at) }));
  if (line.keep_going === "start_again") out.push(t("runStatus.hint.startAgain"));
  return out;
}

export interface NextLink {
  to: string;
  label: string;
}

/** The screen where the owner can do what is needed first. Null when it is on every screen, or nowhere. */
export function nextLink(line: RunStatusLine): NextLink | null {
  const task = line.task_id ? `/tasks/${line.task_id}` : null;
  const toTask = task ? { to: task, label: t("runStatus.link.task") } : null;
  // Without a held call it is the start of an AI app that waits: asked on its own page.
  const toApps = { to: "/external-agents", label: t("runStatus.link.apps") };
  const byBlock: Partial<Record<KeepGoingBlock, NextLink | null>> = {
    newer_run: toTask,
    task_paused: toTask,
    task_moved: toTask,
    no_assignee: toTask,
    reassigned: toTask,
    company_stopped: { to: "/employees?view=map", label: t("runStatus.link.team") },
    owner_pause: { to: `/employees/${line.employee_id}`, label: t("runStatus.link.employee", { name: line.employee_name }) },
    approval: asksOwner(line) ? { to: "/questions", label: t("questions.answer") } : line.approval_id ? { to: "/reviews", label: t("runStatus.link.approval") } : toApps,
    budget: { to: "/budgets", label: t("runStatus.link.budget") },
  };
  if (line.blocked_by) return byBlock[line.blocked_by] ?? null;
  switch (line.reason) {
    case "agent_too_old":
      return toApps;
    case "in_review":
    case "some_changes_denied":
    case "nothing_changed":
      return task ? { to: task, label: t("runStatus.link.result") } : null;
    case "budget_cap":
    case "budget_unchecked":
    case "no_token_limit_sent":
      return { to: "/budgets", label: t("runStatus.link.budget") };
    case "repository_company":
      return { to: "/repositories", label: t("runStatus.link.repositoryCompany") };
    case "choose_repository":
    case "download_repository":
    case "repository_closed":
    case "repository_not_trusted":
    case "agent_files":
    case "changes_denied":
    case "git_missing":
      return toTask;
    case "model_sign_in":
    case "model_limit":
    case "no_model":
      return { to: "/connections", label: t("runStatus.link.connections") };
    default:
      return null;
  }
}
