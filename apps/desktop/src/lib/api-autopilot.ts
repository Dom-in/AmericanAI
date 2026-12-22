/**
 * Boss autopilot (aai-app: autopilot.rs). Same mirroring rules as `api.ts`:
 * field names and enum spellings follow the Rust serde output exactly.
 */
import { call, type IsoDateTime, type ProjectId, type Uuid } from "./api";
import type { PlanSessionId, PlanningSession } from "./api-planning";

export type AutopilotState = "needs_answers" | "plan_failed" | "running" | "stopped" | "finished";

export interface AutopilotHire {
  skill: string;
  job_title: string;
  employee_id: Uuid;
  employee_name: string;
  model: string | null;
  reused: boolean;
}

export interface AutopilotGap {
  skill: string;
  reason: string;
}

export interface NotStarted {
  task_id: Uuid;
  title: string;
  reason: string;
}

export interface AutopilotReport {
  state: AutopilotState;
  session: PlanningSession;
  project_id: ProjectId | null;
  hires: AutopilotHire[];
  gaps_left: AutopilotGap[];
  started: Uuid[];
  not_started: NotStarted[];
}

export interface AutopilotProgress {
  project_id: ProjectId;
  company_id: Uuid;
  session_id: PlanSessionId;
  goal: string;
  state: AutopilotState;
  hires: AutopilotHire[];
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
  started_tasks: Uuid[];
  tasks_total: number;
  tasks_done: number;
  tasks_working: number;
  tasks_waiting: number;
  tasks_failed: number;
}

/** Hires when the owner does not say, and the most one goal may hire (autopilot.rs). */
export const DEFAULT_MAX_HIRES = 3;
export const MAX_HIRES_CEILING = 10;

export const autopilotApi = {
  start: (companyId: Uuid, goal: string, maxHires: number) => call<AutopilotReport>("autopilot_start", { companyId, goal, maxHires }),
  handOver: (id: PlanSessionId, maxHires: number) => call<AutopilotReport>("autopilot_session", { id, maxHires }),
  list: (companyId: Uuid) => call<AutopilotProgress[]>("autopilot_list", { companyId }),
  stop: (projectId: ProjectId) => call<null>("autopilot_stop", { projectId }),
} as const;
