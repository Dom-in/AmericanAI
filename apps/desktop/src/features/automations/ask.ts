/**
 * "Ask me first" on the Automations screen (aai-automation ask.rs). Pure:
 * reads the question that is already in front of a step and builds the one
 * the owner wants. The backend checks everything again, and no choice here
 * lets silence count as a yes.
 */
import type { PendingApproval, Workflow, WorkflowStep } from "@/lib/api-automations";

/** `Unanswered` (serde tag `type`). */
export type Unanswered = { type: "wait" } | { type: "remind"; hours: number } | { type: "deny"; hours: number };

/** `AskStep`. */
export interface AskStep {
  question: string;
  if_unanswered: Unanswered;
}

export const UNANSWERED = ["remind", "wait", "deny"] as const;
export const MAX_QUESTION = 500;
export const MAX_HOURS = 720;
const DEFAULT_HOURS = 24;

export interface AskForm {
  question: string;
  choice: Unanswered["type"];
  hours: number;
}

export const stepLabel = (s: Pick<WorkflowStep, "id" | "name">): string => s.name.trim() || s.id;

/** Steps that do something; only those can be asked about. */
export const askableSteps = (wf: Pick<Workflow, "steps">): WorkflowStep[] => wf.steps.filter((s) => s.type === "action");

const exits = (s: WorkflowStep): unknown[] => [s.next, s.then, s.otherwise, s.on_timeout, s.on_reject];

/** The question every way to `stepId` leads through; the same rule as the backend's `ask::before`. */
export function questionBefore(wf: Pick<Workflow, "steps" | "entry">, stepId: string): WorkflowStep | null {
  if (wf.entry === stepId) return null;
  const into = wf.steps.filter((s) => exits(s).includes(stepId));
  const only = into[0];
  if (into.length !== 1 || !only || only.type !== "approval" || only.next !== stepId || only.on_reject === stepId) return null;
  return only;
}

/** The form for `stepId`: what is set now, or a reminder a day for a new question. */
export function askForm(wf: Pick<Workflow, "steps" | "entry">, stepId: string, suggestion: string): AskForm {
  const now = questionBefore(wf, stepId);
  if (!now) return { question: suggestion, choice: "remind", hours: DEFAULT_HOURS };
  const secs = typeof now.timeout_secs === "number" ? now.timeout_secs : null;
  return {
    question: typeof now.prompt === "string" ? now.prompt : "",
    choice: secs === null ? "wait" : now.if_unanswered === "remind" ? "remind" : "deny",
    hours: secs === null ? DEFAULT_HOURS : Math.max(1, Math.round(secs / 3600)),
  };
}

export type AskProblem = "needQuestion" | "needHours";

export function askProblems(f: AskForm): AskProblem[] {
  const out: AskProblem[] = [];
  const length = [...f.question.trim()].length;
  if (length === 0 || length > MAX_QUESTION) out.push("needQuestion");
  if (f.choice !== "wait" && !(Number.isInteger(f.hours) && f.hours >= 1 && f.hours <= MAX_HOURS)) out.push("needHours");
  return out;
}

export const toAskStep = (f: AskForm): AskStep => ({
  question: f.question.trim(),
  if_unanswered: f.choice === "wait" ? { type: "wait" } : { type: f.choice, hours: f.hours },
});

/** What happens to a held run without an answer, and when; `null` when it just waits. */
export function unansweredNote(p: Pick<PendingApproval, "if_unanswered" | "run">): { key: "heldRemind" | "heldDeny"; at: string } | null {
  if (!p.if_unanswered || !p.run.wake_at) return null;
  return { key: p.if_unanswered === "remind" ? "heldRemind" : "heldDeny", at: p.run.wake_at };
}
