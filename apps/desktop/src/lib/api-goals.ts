/**
 * Company goals (aai-workforce goals/store.rs; aai-app goals.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime, type ProjectId, type TaskId, type Uuid } from "./api";

export const GOAL_STATUSES = ["active", "paused", "reached", "dropped"] as const;
export type GoalStatus = (typeof GOAL_STATUSES)[number];

export interface Goal {
  id: Uuid;
  company_id: CompanyId;
  title: string;
  /** Why it matters; may be empty. */
  why: string;
  status: GoalStatus;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export interface GoalEdit {
  title: string;
  why: string;
  status: GoalStatus;
}

export type GoalTarget = { kind: "project"; id: ProjectId } | { kind: "task"; id: TaskId };

/** `TaskGoal`: `via` says whether the link is the task's own, a parent task's or its project's. */
export interface TaskGoal {
  task_id: TaskId;
  goal_id: Uuid;
  via: "task" | "parent" | "project";
  done: boolean;
  cancelled: boolean;
}

export interface CompanyGoals {
  company_id: CompanyId;
  /** Oldest first. */
  goals: Goal[];
  projects: { project_id: ProjectId; goal_id: Uuid }[];
  /** Every task that works towards a goal. */
  tasks: TaskGoal[];
  title_max_chars: number;
  why_max_chars: number;
}

export const goalsApi = {
  list: (companyId: CompanyId) => call<CompanyGoals>("company_goals", { companyId }),
  save: (companyId: CompanyId, id: Uuid | null, edit: GoalEdit) => call<Goal>("company_goal_save", { companyId, id, edit }),
  link: (companyId: CompanyId, target: GoalTarget, goalId: Uuid | null) => call<null>("company_goal_link", { companyId, target, goalId }),
} as const;
