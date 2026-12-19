/**
 * CEO planning (aai-planner: plan.rs, critique.rs, session.rs, validate.rs;
 * aai-app: planning.rs). Same mirroring rules as `api.ts`: field names and
 * enum spellings follow the Rust serde output exactly.
 */
import { call, type IsoDateTime, type Uuid } from "./api";

export type PlanSessionId = Uuid;

export type PlanSeverity = "low" | "medium" | "high";
export type PlanTaskKind = "feature" | "bug" | "improvement" | "research" | "tech_debt" | "infrastructure" | "documentation" | "testing" | "release" | "other";
export type PlanPriority = "low" | "normal" | "high" | "critical";
export type EstimateUnit = "points" | "hours" | "days";
export type OwnerRole = "ceo" | "director" | "manager" | "specialist";

export interface OpenQuestion {
  key: string;
  question: string;
  blocks: string[];
  answer: string | null;
}

export interface PlanRisk {
  description: string;
  severity: PlanSeverity;
  mitigation: string | null;
}

export interface PlanMilestone {
  key: string;
  title: string;
  description: string;
  exit_criteria: string[];
}

export interface Estimate {
  value: number;
  unit: EstimateUnit;
  basis: string;
}

export interface SuggestedOwner {
  employee_id: Uuid | null;
  role: OwnerRole | null;
  skills: string[];
  reason: string;
  resolved_by?: "model" | "resolver";
}

export interface PlanTask {
  key: string;
  title: string;
  description: string;
  kind: PlanTaskKind;
  acceptance_criteria: string[];
  required_skills: string[];
  required_tools: string[];
  priority: PlanPriority;
  estimate: Estimate | null;
  depends_on: string[];
  milestone: string;
  suggested_owner: SuggestedOwner | null;
  needs_human_approval: boolean;
  approval_reason: string | null;
}

export interface StaffingGap {
  skill: string;
  needed_by: string[];
  suggestion: string;
}

/** `aai_planner::Plan`. */
export interface Plan {
  version: number;
  objective: string;
  project_name: string;
  summary: string;
  assumptions: string[];
  open_questions: OpenQuestion[];
  risks: PlanRisk[];
  milestones: PlanMilestone[];
  tasks: PlanTask[];
  staffing_gaps: StaffingGap[];
}

export interface Finding {
  check: string;
  severity: PlanSeverity;
  task_keys: string[];
  message: string;
}

export type CritiqueOutcome =
  | { outcome: "not_requested" }
  | { outcome: "completed"; critique: { findings: Finding[]; verdict: "accept" | "revise" }; model: string | null }
  | { outcome: "unavailable"; reason: string }
  // Not run for this revision (e.g. blocking questions are still open); it runs on the one that answers them.
  | { outcome: "skipped"; reason: string };

export interface ValidationIssue {
  code: string;
  subject: string;
  message: string;
  related: string[];
}

export type PlannerActor = { kind: "owner"; id: string } | { kind: "employee"; id: Uuid } | { kind: "policy"; name: string };

export type Producer =
  | { kind: "initial_draft"; requested_by: PlannerActor }
  | { kind: "revision"; by: PlannerActor; feedback: string | null; answered: string[]; addressed_critique: boolean };

export interface Revision {
  number: number;
  plan: Plan;
  critique: CritiqueOutcome;
  produced_by: Producer;
  model: string | null;
  attempts: number;
  warnings: ValidationIssue[];
  notes: string[];
  created_at: IsoDateTime;
}

export type SessionStatus = "drafting" | "needs_answers" | "awaiting_approval" | "approved" | "applied" | "rejected" | "failed";

export interface ApprovalRecord {
  decision: "approved" | "rejected";
  by: PlannerActor;
  at: IsoDateTime;
  revision: number;
  owner_approval_required: boolean;
  reason: string | null;
}

/** `aai_planner::PlanningSession`. */
export interface PlanningSession {
  id: PlanSessionId;
  company: Uuid;
  requested_by: PlannerActor;
  objective: string;
  status: SessionStatus;
  failure_reason: string | null;
  revisions: Revision[];
  answers: Record<string, string>;
  approval: ApprovalRecord | null;
  project: Uuid | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export interface Answer {
  question: string;
  answer: string;
}

/** `aai_planner::ApplyReport`. */
export interface ApplyReport {
  session: PlanSessionId;
  project: Uuid;
  milestones: Record<string, string>;
  tasks: Record<string, Uuid>;
  created_now: number;
  reused: number;
  already_applied: boolean;
}

/** aai-app `PlanApproval`. */
export interface PlanApproval {
  session: PlanningSession;
  report: ApplyReport;
}

export const planningApi = {
  sessions: (companyId: Uuid) => call<PlanningSession[]>("planning_sessions", { companyId }),
  session: (id: PlanSessionId) => call<PlanningSession>("planning_session", { id }),
  /** Resolves when the CEO's draft is finished (or has failed): this can take a while. */
  start: (companyId: Uuid, objective: string) => call<PlanningSession>("plan_start", { companyId, objective }),
  revise: (id: PlanSessionId, feedback: string | null, answers: Answer[]) => call<PlanningSession>("plan_revise", { id, feedback, answers }),
  retry: (id: PlanSessionId) => call<PlanningSession>("plan_retry", { id }),
  approve: (id: PlanSessionId) => call<PlanApproval>("plan_approve", { id }),
  reject: (id: PlanSessionId, reason: string) => call<PlanningSession>("plan_reject", { id, reason }),
} as const;
