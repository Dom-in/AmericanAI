/**
 * Presentation logic for CEO planning: status labels and the actions each
 * status allows (mirroring aai-planner's service checks; the backend still
 * decides), honest wording for estimates, and the owner's answers. Pure, unit tested.
 */
import type { Answer, Estimate, Plan, PlanningSession, PlanSeverity, Revision, SessionStatus } from "./api-planning";
import type { WorkTone } from "./work";

export const SESSION_STATUS: Record<SessionStatus, { label: string; tone: WorkTone; meaning: string }> = {
  drafting: { label: "Drafting", tone: "accent", meaning: "The CEO is writing the plan." },
  needs_answers: { label: "Needs answers", tone: "warn", meaning: "The CEO has questions that block part of the plan." },
  awaiting_approval: { label: "Awaiting approval", tone: "warn", meaning: "The plan is ready for your review." },
  approved: { label: "Approved", tone: "accent", meaning: "Approved; its project and tasks are being created." },
  applied: { label: "Applied", tone: "ok", meaning: "The project, milestones and tasks exist." },
  rejected: { label: "Rejected", tone: "neutral", meaning: "Closed without creating anything." },
  failed: { label: "Failed", tone: "danger", meaning: "The CEO could not produce a usable plan." },
};

export const SEVERITY_TONE: Record<PlanSeverity, WorkTone> = { low: "neutral", medium: "warn", high: "danger" };

/** What the owner may do with a session in a given state (aai-planner service/review.rs, draft.rs, apply.rs). */
export function sessionActions(status: SessionStatus): { revise: boolean; approve: boolean; reject: boolean; retry: boolean } {
  return {
    revise: status === "needs_answers" || status === "awaiting_approval",
    // An approved session whose tasks were not all created is finished by approving again.
    approve: status === "awaiting_approval" || status === "approved",
    reject: status === "needs_answers" || status === "awaiting_approval" || status === "failed",
    retry: status === "failed" || status === "drafting",
  };
}

export function latestRevision(session: PlanningSession): Revision | null {
  return session.revisions.at(-1) ?? null;
}

/** Questions the plan still needs answered, with nothing from the owner yet. */
export function unansweredQuestions(plan: Plan): Plan["open_questions"] {
  return plan.open_questions.filter((q) => !q.answer?.trim());
}

/** The answers the owner typed, blanks dropped, in question order. */
export function collectAnswers(plan: Plan, typed: Record<string, string>): Answer[] {
  return plan.open_questions.flatMap((q) => {
    const answer = typed[q.key]?.trim();
    return answer ? [{ question: q.key, answer }] : [];
  });
}

const UNIT: Record<Estimate["unit"], [string, string]> = { points: ["point", "points"], hours: ["hour", "hours"], days: ["day", "days"] };

/** "3 days (based on: ...)". The planner rejects estimates without a basis, so one is always shown. */
export function describeEstimate(estimate: Estimate | null): string {
  if (!estimate) return "No estimate";
  const [one, many] = UNIT[estimate.unit];
  const value = Number.isInteger(estimate.value) ? String(estimate.value) : estimate.value.toFixed(1);
  return `${value} ${estimate.value === 1 ? one : many}`;
}

/** Sessions with the most recent activity first. */
export function sortSessions(sessions: readonly PlanningSession[]): PlanningSession[] {
  return [...sessions].sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}
