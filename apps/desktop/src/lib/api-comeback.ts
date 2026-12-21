/**
 * Bringing a retired employee back (aai-app admin/comeback.rs, src-tauri commands/companies.rs).
 * They return paused; the owner's Resume starts their work. Same mirroring rules as `api.ts`.
 */
import { call, type DepartmentId, type Employee, type EmployeeId } from "./api";

/** `ComebackObstacle`: serde `tag = "kind"`, snake_case. */
export type ComebackObstacle = { kind: "company_full"; max: number } | { kind: "has_ceo"; name: string };

/** `EmployeeComeback`: where they can go, and what waits for them. */
export interface EmployeeComeback {
  obstacle: ComebackObstacle | null;
  /** Their old manager, when still able to manage them. */
  manager_id: EmployeeId | null;
  manager_gone: boolean;
  /** Their old department, when it still has room. */
  department_id: DepartmentId | null;
  /** Name of their old department when it is full. */
  department_full: string | null;
  /** Tools they had that the company still allows. */
  tools: string[];
  extra_authority: boolean;
  timer_on: boolean;
  standing_approvals: number;
  open_tasks: number;
  /** Names of enabled automations that give them work. */
  automations: string[];
}

export interface Comeback {
  manager_id: EmployeeId | null;
  department_id: DepartmentId | null;
  /** Null when there was nothing to give back; the backend refuses null when there was. */
  restore_rights: boolean | null;
  pause_reason: string;
}

export const comebackApi = {
  preview: (id: EmployeeId) => call<EmployeeComeback>("employee_comeback", { id }),
  bringBack: (id: EmployeeId, how: Comeback) => call<Employee>("employee_bring_back", { id, how }),
};
