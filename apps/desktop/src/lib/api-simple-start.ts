/**
 * The guided start (src-tauri commands/simple_start.rs over aai-app
 * simple_start.rs). Same mirroring rules as `api.ts` (snake_case, `Option` as
 * null). None of these calls a model.
 */
import { call, type AccountId, type CompanyId, type Conversation, type EmployeeId } from "./api";

/** `StartCost`: what using a model costs, as far as it is known. */
export type StartCost = "local" | "listed_free" | "metered" | "test_only";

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
  account_id: AccountId;
  model_id: string;
}

/** `SimpleStarted`. */
export interface SimpleStarted {
  company_id: CompanyId;
  employee_id: EmployeeId;
  conversation_id: string;
}

export const simpleStartApi = {
  /** Connected models a first employee could use, best first. */
  models: () => call<StartModel[]>("simple_start_models"),
  /** Creates the company, the employee and an empty chat. */
  begin: (request: SimpleStartRequest) => call<SimpleStarted>("simple_start_begin", { request }),
  /** An empty chat with an employee that already has an AI chosen. */
  chat: (employeeId: EmployeeId) => call<Conversation>("simple_start_chat", { employeeId }),
};
