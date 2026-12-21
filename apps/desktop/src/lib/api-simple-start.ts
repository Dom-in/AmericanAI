/**
 * The guided start (src-tauri commands/simple_start.rs over aai-app
 * simple_start.rs). Same mirroring rules as `api.ts` (snake_case, `Option` as
 * null). None of these calls a model.
 */
import { call, type AccountId, type CompanyId, type EmployeeId } from "./api";

/** `StartCost`: what using a model costs, as far as it is known. */
export type StartCost = "local" | "listed_free" | "plan" | "metered" | "local_server" | "may_charge" | "test_only";

/** `StartAi`: a model of a connected account, a vendor app on the owner's own account, or none yet (work waits until one is connected). */
export type StartAi = { kind: "model"; account_id: AccountId; model_id: string } | { kind: "agent"; agent_id: string } | { kind: "later" };

/** `StartModel`. */
export interface StartModel {
  account_id: AccountId;
  account_name: string;
  provider: string;
  provider_name: string;
  model_id: string;
  display_name: string;
  cost: StartCost;
}

/** `SimpleStartRequest`. */
export interface SimpleStartRequest {
  /** Hire into this company; null creates one called `company_name`. */
  company_id: CompanyId | null;
  company_name: string;
  employee_name: string;
  employee_title: string;
  goal: string;
  ai: StartAi;
}

/** `SimpleStarted`. */
export interface SimpleStarted {
  company_id: CompanyId;
  employee_id: EmployeeId;
}

export const simpleStartApi = {
  /** Connected models a first employee could use, best first. */
  models: () => call<StartModel[]>("simple_start_models"),
  /** Creates the company and the employee. */
  begin: (request: SimpleStartRequest) => call<SimpleStarted>("simple_start_begin", { request }),
  /** Gives an employee made without an AI the one connected since. Calls no model. */
  connect: (employeeId: EmployeeId, ai: StartAi) => call<void>("simple_start_connect", { employeeId, ai }),
};
