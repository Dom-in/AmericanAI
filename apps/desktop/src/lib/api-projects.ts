/**
 * Projects and milestones (aai-tasks: model.rs, status.rs, milestone.rs,
 * progress.rs, history.rs, service/reports.rs; aai-app: projects.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type Actor, type CompanyId, type EmployeeWorkload, type IsoDateTime, type ProjectId, type Task, type TaskCounts, type TaskId, type TaskStatus, type Uuid } from "./api";

export const PROJECT_STATUSES = ["planning", "active", "paused", "completed", "cancelled"] as const;
export type ProjectStatus = (typeof PROJECT_STATUSES)[number];

export interface Project {
  id: ProjectId;
  company: CompanyId;
  name: string;
  description: string;
  objectives: string[];
  status: ProjectStatus;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export interface NewProject {
  company: CompanyId;
  name: string;
  description?: string;
  objectives?: string[];
  /** `planning` (default) or `active`. */
  status?: ProjectStatus | null;
}

/** `ProjectPatch`: omit a field to leave it unchanged. */
export interface ProjectPatch {
  name?: string;
  description?: string;
  objectives?: string[];
}

/** `Completion`: absent (`null`) when there is nothing to measure. */
export interface Completion {
  percent: number;
  basis: "effort" | "task_count";
  done: number;
  total: number;
}

export type ProjectRiskKind = "overdue_task" | "unassigned_past_deadline" | "failed_task" | "blocked_chain";

export interface ProjectRisk {
  kind: ProjectRiskKind;
  severity: "low" | "medium" | "high";
  task: TaskId;
  affected: TaskId[];
  message: string;
}

export interface ProjectProgress {
  project: ProjectId;
  counts: TaskCounts;
  completion: Completion | null;
  /** Most severe first. */
  risks: ProjectRisk[];
  computed_at: IsoDateTime;
}

export type MilestoneId = Uuid;
export type MilestoneStatus = "empty" | "not_started" | "in_progress" | "reached";

export interface Milestone {
  id: MilestoneId;
  company: CompanyId;
  project: ProjectId | null;
  name: string;
  description: string;
  due_date: IsoDateTime | null;
  phase: string | null;
  order: number;
  status: MilestoneStatus;
  reached_at: IsoDateTime | null;
  first_reached_at: IsoDateTime | null;
  reach_count: number;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export interface MilestoneProgress {
  milestone: Milestone;
  counts: TaskCounts;
  completion: Completion | null;
  overdue: boolean;
}

export interface StatusHistoryEntry {
  seq: number;
  task: TaskId;
  company: CompanyId;
  from: TaskStatus | null;
  to: TaskStatus;
  at: IsoDateTime;
  actor: Actor;
  reason: string | null;
  cause: string;
  failure_category: string | null;
}

export interface DepartmentProgress {
  department: Uuid | null;
  counts: TaskCounts;
  completion: Completion | null;
  overdue: number;
  blocked: number;
  behind: boolean;
  behind_reasons: string[];
}

export interface ProjectDashboard {
  project: Project;
  progress: ProjectProgress;
  milestones: MilestoneProgress[];
  by_department: DepartmentProgress[];
  by_assignee: EmployeeWorkload[];
  unassigned_open: number;
  recent_changes: StatusHistoryEntry[];
  computed_at: IsoDateTime;
}

/** aai-app `ProjectRow`. */
export interface ProjectRow {
  project: Project;
  progress: ProjectProgress;
}

/** aai-app `ProjectView`. */
export interface ProjectView {
  dashboard: ProjectDashboard;
  tasks: Task[];
}

/** aai-app `NewProjectMilestone`. */
export interface NewProjectMilestone {
  name: string;
  description?: string;
  due_date?: IsoDateTime | null;
}

export const projectsApi = {
  projectsList: (companyId: CompanyId) => call<ProjectRow[]>("projects_list", { companyId }),
  projectGet: (id: ProjectId) => call<ProjectView>("project_get", { id }),
  projectCreate: (project: NewProject) => call<Project>("project_create", { project }),
  projectUpdate: (id: ProjectId, patch: ProjectPatch) => call<Project>("project_update", { id, patch }),
  projectSetStatus: (id: ProjectId, status: ProjectStatus) => call<Project>("project_set_status", { id, status }),
  projectMilestoneCreate: (projectId: ProjectId, milestone: NewProjectMilestone) => call<Milestone>("project_milestone_create", { projectId, milestone }),
} as const;
