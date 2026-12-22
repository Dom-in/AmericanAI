/**
 * The Bridge Network page (aai-app `bridge`; src-tauri commands/bridge.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

/** Why other computers cannot reach this one although it is switched on. */
export type BridgeProblem = "address_gone" | "port_in_use" | "key_missing";
/** Why this computer no longer tries to reach the main one. */
export type MainProblem = "removed_there" | "another_computer" | "version" | "no_address" | "refused";
export type JoinFailure = "not_a_code" | "own_code" | "already_linked" | "not_reachable" | "code_refused" | "another_computer" | "version";
/** `tasks` can only be switched off for the main computer; on goes through `workAllow`. */
export type BridgePermission = "models" | "reports" | "tasks";

export interface LocalAddress {
  ip: string;
  /** Name of the network adapter, e.g. "Wi-Fi". */
  adapter: string;
  main: boolean;
}

export interface PairedComputer {
  id: string;
  name: string;
  connected: boolean;
  /** The owner has not confirmed the numbers on this computer yet. */
  waiting: boolean;
  check_number: string | null;
  paired_at: IsoDateTime;
  last_seen_at: IsoDateTime | null;
  /** `computers`: we use its models. `main`: it may use ours. */
  models_allowed: boolean;
  reports_allowed: boolean;
  /** `computers`: tasks may be given to it. `main`: it may give this one tasks. */
  tasks_allowed: boolean;
  models: string[];
  cpu_percent: number | null;
  memory_total_bytes: number | null;
  memory_available_bytes: number | null;
  /** `ip:port`, only for the main computer. */
  address: string | null;
}

export interface BridgeStatus {
  on: boolean;
  /** The emergency stop is on: nothing is connected, whatever `on` says. */
  stopped: boolean;
  this_computer: string;
  accepts_computers: boolean;
  listening: string | null;
  problem: BridgeProblem | null;
  addresses: LocalAddress[];
  code_expires_at: IsoDateTime | null;
  /** Computers whose models this one can use. */
  computers: PairedComputer[];
  /** The computer that can use the models of this one. */
  main: PairedComputer | null;
  main_problem: MainProblem | null;
  own_models: string[];
  /** How tasks of the main computer are done here, once that was set up. */
  work: WorkSetup | null;
  /** Its tasks: open ones first, then the last ones that ended. */
  requests: WorkRequest[];
  /** False: the tasks' title and text and the folder are left out for this person. */
  may_see_work: boolean;
}

export interface WorkRules {
  folder: string;
  change_files: boolean;
  account_id: string;
  model_id: string;
  /** The model is not on this computer; needs a monthly limit. */
  paid: boolean;
  monthly_limit_usd: number | null;
  company_name: string;
  employee_name: string;
  employee_title: string;
}

export type WorkSetup = Omit<WorkRules, "company_name" | "employee_name" | "employee_title"> & {
  company_id: string;
  without_asking_until: IsoDateTime | null;
};

export interface WorkModel {
  account_id: string;
  account_name: string;
  model_id: string;
  display_name: string;
  on_this_computer: boolean;
  /** Known to use tools, which this work needs; false until it was checked. */
  tools_checked: boolean;
}

export type RequestState = "asking" | "running" | "done" | "failed" | "refused" | "stopped";

export interface WorkRequest {
  id: string;
  device_id: string;
  device_name: string;
  title: string;
  /** Written on the other computer. */
  body: string;
  state: RequestState;
  by_allowance: boolean;
  task_id: string | null;
  /** Why it ended, in the backend's English. */
  detail: string | null;
  created_at: IsoDateTime;
}

export type HandOverStage = "sent" | "asking" | "working" | "needs_owner" | "done" | "failed" | "returned" | "taken_back";

/** The last time a task was given to a linked computer. */
export interface HandOver {
  task_id: string;
  device_id: string;
  device_name: string;
  stage: HandOverStage;
  detail: string | null;
  created_at: IsoDateTime;
}

export interface PairingCode {
  code: string;
  expires_at: IsoDateTime;
}

/** serde `tag = "outcome"`. */
export type JoinOutcome = { outcome: "linked"; main: string } | { outcome: "failed"; why: JoinFailure };

export const bridgeApi = {
  status: () => call<BridgeStatus>("bridge_status"),
  /** Let other computers connect to this one on this address. Switches the Bridge on. */
  accept: (ip: string) => call<void>("bridge_accept_computers", { ip }),
  setOn: (on: boolean) => call<void>("bridge_set_on", { on }),
  newCode: () => call<PairingCode>("bridge_new_code"),
  cancelCode: () => call<void>("bridge_cancel_code"),
  join: (code: string) => call<JoinOutcome>("bridge_join", { code }),
  confirm: (id: string) => call<void>("bridge_confirm", { id }),
  setPermission: (id: string, permission: BridgePermission, allowed: boolean) => call<void>("bridge_set_permission", { id, permission, allowed }),
  setMainAddress: (address: string) => call<void>("bridge_set_main_address", { address }),
  remove: (id: string) => call<void>("bridge_remove", { id }),
  startOver: () => call<void>("bridge_start_over"),
  workModels: () => call<WorkModel[]>("bridge_work_models"),
  /** The system's folder dialog; null when it was closed. */
  pickFolder: () => call<string | null>("bridge_work_pick_folder"),
  workAllow: (id: string, rules: WorkRules) => call<void>("bridge_work_allow", { id, rules }),
  /** 0: ask before every task again. */
  workWithoutAsking: (id: string, hours: number) => call<void>("bridge_work_without_asking", { id, hours }),
  workAnswer: (request: string, yes: boolean) => call<void>("bridge_work_answer", { request, yes }),
  workStop: (request: string) => call<void>("bridge_work_stop", { request }),
  handOver: (task: string, device: string) => call<HandOver>("bridge_hand_over", { task, device }),
  takeBack: (task: string) => call<void>("bridge_take_back", { task }),
  handOverOf: (task: string) => call<HandOver | null>("bridge_hand_over_of", { task }),
} as const;
