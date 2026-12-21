/**
 * The Today panel: what needs the owner, what is moving and what was finished
 * today, built only from the briefing and task history. Pure, unit tested.
 */
import type { Briefing, IsoDateTime } from "./api";
import { AGENT_STATUS, splitWork } from "./work";
import { askText } from "./ask";
import { backendLine, taskTitle } from "./backendText";
import { t, localizeFields } from "@/lib/i18n";

export type NeedKind = "approval" | "review" | "error" | "blocked" | "failed" | "waiting" | "interrupted";

/** One line of "Needs you", with where to act on it. */
export interface NeedItem {
  key: string;
  kind: NeedKind;
  title: string;
  detail: string | null;
  to: string;
  /** For work errors: the task whose error can be dismissed. */
  dismissTask: string | null;
}

export const NEED_LABEL: Record<NeedKind, string> = {
  approval: "Approve?",
  review: "Review",
  error: "Could not continue",
  blocked: "Blocked",
  failed: "Failed",
  waiting: "Waiting",
  interrupted: "Interrupted",
};
localizeFields(NEED_LABEL, "lib.need", ["approval", "review", "error", "blocked", "failed", "waiting", "interrupted"]);

/** Everything in the briefing that waits on the owner, decisions first. */
export function needsYou(b: Briefing): NeedItem[] {
  const items: NeedItem[] = [];
  const { waiting } = splitWork(b);
  for (const a of b.pending_approvals)
    items.push({ key: `a-${a.request.id}`, kind: "approval", title: askText(a.request.tool, a.employee_name ?? t("lib.anEmployee")), detail: a.request.summary, to: "/reviews", dismissTask: null });
  // An employee that asked something waits like one held for approval, but needs an answer.
  for (const r of waiting)
    if (r.question_id) items.push({ key: `q-${r.question_id}`, kind: "waiting", title: t("questions.needTitle", { name: r.employee_name }), detail: taskTitle(r.task_title) ?? null, to: "/questions", dismissTask: null });
  for (const t of b.reviewing_tasks) items.push({ key: `r-${t.id}`, kind: "review", title: taskTitle(t.title), detail: t.assignee_name, to: "/reviews", dismissTask: null });
  for (const e of b.work_errors) items.push({ key: `e-${e.task_id}`, kind: "error", title: t("lib.workStoppedError"), detail: backendLine(e.message) || null, to: `/tasks/${e.task_id}`, dismissTask: e.task_id });
  for (const t of b.blocked_tasks) items.push({ key: `b-${t.id}`, kind: "blocked", title: taskTitle(t.title), detail: backendLine(t.status_reason?.message) || t.assignee_name, to: `/tasks/${t.id}`, dismissTask: null });
  for (const t of b.failed_tasks) items.push({ key: `f-${t.id}`, kind: "failed", title: taskTitle(t.title), detail: backendLine(t.status_reason?.message) || t.assignee_name, to: `/tasks/${t.id}`, dismissTask: null });
  // Runs waiting for an approval or an answer are already listed as that.
  for (const r of waiting) {
    if (r.status === "waiting_for_approval" || r.question_id) continue;
    items.push({ key: `w-${r.id}`, kind: "waiting", title: `${r.employee_name}: ${AGENT_STATUS[r.status].label.toLowerCase()}`, detail: waitingDetail(r), to: `/agents/${r.id}`, dismissTask: null });
  }
  for (const r of b.recovery?.interrupted ?? []) {
    if (r.resumed) continue;
    items.push({ key: `i-${r.run_id}`, kind: "interrupted", title: t("lib.interruptedOnClose", { name: r.employee_name }), detail: backendLine(r.not_resumed_reason) || t("lib.notContinued"), to: `/agents/${r.run_id}`, dismissTask: null });
  }
  return items;
}

/**
 * What a waiting run's line says under its title. Waiting for a model, the
 * recorded reason is the app's technical text ("all options exhausted: …"), so a
 * plain sentence in the owner's language stands there instead.
 */
export function waitingDetail(r: Briefing["waiting_runs"][number]): string | null {
  if (r.status === "waiting_for_resources") return t("lib.waitsForAi");
  return backendLine(r.status_reason) || (taskTitle(r.task_title) ?? null);
}

/** Local midnight of `now`, as the instant the backend compares with. */
export function startOfToday(now: Date = new Date()): IsoDateTime {
  const d = new Date(now);
  d.setHours(0, 0, 0, 0);
  return d.toISOString();
}
