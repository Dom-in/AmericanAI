/**
 * Plan, then approve, then execute (aai-workforce plan_gate, aai-app plan_first).
 * Same mirroring rules as `api.ts`. Approving a plan or requesting changes uses
 * `api.approvalApprove` / `api.approvalReject`: a plan is a held `plan.submit` call.
 */
import { call, type ApprovalId, type CompanyId, type EmployeeId, type RunId, type TaskId } from "./api";

/** `PlanScope`. */
export type PlanScope = { scope: "company"; id: CompanyId } | { scope: "employee"; id: EmployeeId } | { scope: "task"; id: TaskId };

/** `PlanFirstMode`. */
export type PlanFirstMode = { mode: "off" } | { mode: "always" } | { mode: "large"; min_effort: number | null };

/** `TaskPlanRecord`. */
export interface TaskPlanRecord {
  approval_id: ApprovalId;
  task_id: TaskId;
  run_id: RunId;
  edited: string | null;
  edited_by: string | null;
  approved_text: string | null;
}

/** `aai_app::plan_first::TaskPlanFirst`. */
export interface TaskPlanFirst {
  task_mode: PlanFirstMode | null;
  effective: PlanFirstMode;
  required: boolean;
  approved: boolean;
  plans: TaskPlanRecord[];
}

/** Tool id of a plan submission (`aai_workforce::PLAN_SUBMIT`). */
export const PLAN_SUBMIT = "plan.submit";

export const planFirstApi = {
  get: (scope: PlanScope) => call<PlanFirstMode | null>("plan_first_get", { scope }),
  set: (scope: PlanScope, mode: PlanFirstMode | null) => call<void>("plan_first_set", { scope, mode }),
  forTask: (taskId: TaskId) => call<TaskPlanFirst>("task_plan_first", { taskId }),
  edit: (id: ApprovalId, text: string) => call<void>("task_plan_edit", { id, text }),
};
