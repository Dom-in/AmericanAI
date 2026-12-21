/**
 * Automations (aai-automation model.rs, service/engine.rs, store.rs;
 * aai-app automations/). Same mirroring rules as `api.ts`. Definition
 * details the screen does not use (step parameters, positions) are unknown.
 */
import { call, type CompanyId, type IsoDateTime, type Uuid } from "./api";
import type { CheckRunView, CheckView, ModelView } from "./api-automation-checks";
import type { AskStep } from "@/features/automations/ask";
import type { HookSpec } from "@/features/automations/hooks";

export type WorkflowId = Uuid;
export type WorkflowRunId = Uuid;

/** `RunStatus`. */
export type RunStatus = "queued" | "running" | "waiting_approval" | "waiting_event" | "sleeping" | "needs_verification" | "succeeded" | "succeeded_silently" | "failed" | "cancelled";
export type TriggerKind = "schedule" | "event" | "webhook" | "manual";
export type StepStatus = "running" | "retrying" | "sleeping" | "waiting_event" | "waiting_approval" | "interrupted" | "succeeded" | "failed" | "timed_out" | "rejected";

export interface WorkflowStep {
  id: string;
  name: string;
  /** Step kind tag (`action`, `branch`, `approval`, ...). */
  type?: string;
  [key: string]: unknown;
}

/** `Workflow` (the spec is flattened into it). */
export interface Workflow {
  id: WorkflowId;
  version: number;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  company: CompanyId | null;
  name: string;
  description: string;
  enabled: boolean;
  trigger: unknown;
  entry: string;
  steps: WorkflowStep[];
}

export interface TriggerInfo {
  kind: TriggerKind;
  payload: unknown;
  event: unknown;
  actor: string | null;
}

export interface WorkflowRun {
  id: WorkflowRunId;
  workflow_id: WorkflowId;
  workflow_version: number;
  company: CompanyId | null;
  trigger: TriggerInfo;
  status: RunStatus;
  current_step: string | null;
  wake_at: IsoDateTime | null;
  error: string | null;
  failed_step: string | null;
  steps_started: number;
  attempts: number;
  created_at: IsoDateTime;
  started_at: IsoDateTime | null;
  finished_at: IsoDateTime | null;
}

export interface ApprovalDecisionRecord {
  approved: boolean;
  by: string;
  note: string | null;
  at: IsoDateTime;
}

export interface ApprovalState {
  /** `cost`: the owner's per-run cost limit; only the owner decides it. */
  source: "gate" | "risk" | "action" | "cost";
  reference: string | null;
  prompt: string;
  requested_at: IsoDateTime;
  /** How often the owner was asked again. */
  reminders: number;
  decision: ApprovalDecisionRecord | null;
}

export interface StepRun {
  run_id: WorkflowRunId;
  step_id: string;
  seq: number;
  status: StepStatus;
  attempts: number;
  interruptions: number;
  input: unknown;
  output: unknown;
  error: string | null;
  approval: ApprovalState | null;
  wake_at: IsoDateTime | null;
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
}

export interface RunDetail {
  run: WorkflowRun;
  steps: StepRun[];
  workflow: Workflow | null;
}

export interface PendingApproval {
  run: WorkflowRun;
  workflow_name: string;
  step_id: string;
  approval: ApprovalState;
  /** What happens at `run.wake_at` without an answer; `null`: it waits. Never an approval. */
  if_unanswered: "deny" | "remind" | null;
  /** The step an approval lets run. */
  then: string | null;
}

export interface WorkflowStats {
  workflow_id: WorkflowId;
  total: number;
  by_status: Partial<Record<RunStatus, number>>;
  average_duration_ms: number | null;
  last_run_at: IsoDateTime | null;
  last_status: RunStatus | null;
}

/** One automation's health, worked out from its stored runs (`aai_automation::AutomationHealth`; fields this app reads). */
export interface AutomationHealth {
  workflow_id: WorkflowId;
  status: "new" | "healthy" | "failing" | "needs_attention" | "paused";
  /** Failed runs in a row; a success resets it, cancelled runs leave it alone. */
  failure_streak: number;
  last_success_at: IsoDateTime | null;
  last_failure_at: IsoDateTime | null;
  /** The newest failure's error as it was stored. */
  last_error: string | null;
}

/** `aai_automation::HealthSummary` (fields this app reads). */
export interface AutomationHealthSummary {
  automations: AutomationHealth[];
}

export interface UnavailableStep {
  step: string;
  action: string;
  /** Starts with "Not available in this version". */
  reason: string;
}

export interface Availability {
  unavailable: UnavailableStep[];
  trigger_note: string | null;
  needs_company: boolean;
}

export interface AutomationTemplate {
  key: string;
  name: string;
  description: string;
  category: string;
  trigger: string;
  steps: string[];
  availability: Availability;
}

/** `MissedRunPolicy`. */
export type MissedRunPolicy = "run_once" | "skip";

/** `aai_automation::RunOptions`: the owner's choices about when an automation runs. */
export interface RunOptions {
  /** `null` for an automation without a schedule. */
  missed: MissedRunPolicy | null;
  /** How often a failed step is tried again (0: never). */
  retries: number;
  first_wait_secs: number;
  /** Runs after this automation succeeds, instead of on its own trigger. */
  run_after: WorkflowId | null;
}

export interface RunAfter {
  workflow_id: WorkflowId;
  /** `null` when it was deleted. */
  name: string | null;
  state: "on" | "off" | "deleted";
}

export interface AutomationView {
  workflow: Workflow;
  company_name: string | null;
  trigger: string;
  availability: Availability;
  stats: WorkflowStats;
  next_run_at: IsoDateTime | null;
  run_options: RunOptions;
  run_after: RunAfter | null;
  /** What it looks at before it works; null: it works every time. */
  check: CheckView | null;
  /** It gives an employee a task on a schedule, so it can look first. */
  can_check: boolean;
  /** Its own AI model; null: the employee's usual one. */
  model: ModelView | null;
  can_choose_model: boolean;
}

export interface AutomationRunView {
  run: WorkflowRun;
  workflow_name: string;
  /** How its look went; null without one, or while it is looking. */
  check: CheckRunView | null;
}

export interface RunNowOutcome {
  run: WorkflowRun | null;
  skipped: string | null;
}

/** `aai_analytics::schedule_cost::ScheduleEstimate`: a monthly range from past runs. */
export interface ScheduleEstimate {
  runs: number;
  runs_left_out: number;
  per_run_low_usd: number;
  per_run_high_usd: number;
  /** Scheduled runs in the next 30 days. */
  runs_per_month: number;
  monthly_low_usd: number;
  monthly_high_usd: number;
}

/** Why a schedule shows "No estimate yet". */
export type NoEstimate = "no_past_runs" | "no_priced_runs" | "not_recorded" | "unreadable";

export type CalendarSource = { kind: "automation"; workflow_id: WorkflowId } | { kind: "wake_timer"; employee_id: Uuid; interval_minutes: number };

/** `aai_app::automations::calendar::CalendarSchedule`. */
export interface CalendarSchedule {
  source: CalendarSource;
  name: string;
  company_id: CompanyId | null;
  company_name: string | null;
  schedule: string;
  /** Fire times in the asked range, from now on. */
  occurrences: IsoDateTime[];
  /** More fire times fall in the range than were listed. */
  truncated: boolean;
  estimate: ScheduleEstimate | null;
  no_estimate: NoEstimate | null;
  cost_limit_usd: number | null;
}

export interface ScheduleCalendar {
  from: IsoDateTime;
  to: IsoDateTime;
  schedules: CalendarSchedule[];
}

export const automationsApi = {
  templates: () => call<AutomationTemplate[]>("automation_templates"),
  list: (companyId: CompanyId | null) => call<AutomationView[]>("automations_list", { companyId }),
  create: (template: string, companyId: CompanyId | null, timezone: string | null) => call<Workflow>("automation_create", { template, companyId, timezone }),
  /** "On event": one owner event, one action. Created switched off. */
  createHook: (hook: HookSpec) => call<Workflow>("automation_create_hook", { hook }),
  setEnabled: (id: WorkflowId, enabled: boolean) => call<Workflow>("automation_set_enabled", { id, enabled }),
  remove: (id: WorkflowId) => call<null>("automation_delete", { id }),
  runNow: (id: WorkflowId) => call<RunNowOutcome>("automation_run_now", { id }),
  runs: (workflowId: WorkflowId | null, limit: number) => call<AutomationRunView[]>("automation_runs", { workflowId, limit }),
  run: (id: WorkflowRunId) => call<RunDetail>("automation_run_get", { id }),
  approvals: () => call<PendingApproval[]>("automation_approvals"),
  decide: (id: WorkflowRunId, approve: boolean, note: string | null) => call<WorkflowRun>("automation_decide", { id, approve, note }),
  /** Ask the owner before `step` runs; `null` stops asking. Applies from the next run. */
  setAsk: (id: WorkflowId, step: string, ask: AskStep | null) => call<Workflow>("automation_ask_set", { id, step, ask }),
  cancelRun: (id: WorkflowRunId) => call<WorkflowRun>("automation_cancel_run", { id }),
  resolve: (id: WorkflowRunId, retry: boolean) => call<WorkflowRun>("automation_resolve", { id, retry }),
  /** Fire times in `(from, to]` (at most 62 days) of every schedule and wake timer. */
  calendar: (from: IsoDateTime, to: IsoDateTime) => call<ScheduleCalendar>("schedule_calendar", { from, to }),
  setRunOptions: (id: WorkflowId, options: RunOptions) => call<RunOptions>("automation_run_options_set", { id, options }),
  /** "Ask me when one run would exceed $X"; `null` removes it. */
  setCostLimit: (id: WorkflowId, limitUsd: number | null) => call<number | null>("automation_cost_limit_set", { id, limitUsd }),
  /** Last success, last failure and failure streak of every automation in scope. */
  healthSummary: (companyId: CompanyId | null) => call<AutomationHealthSummary>("automation_health_summary", { companyId }),
} as const;
