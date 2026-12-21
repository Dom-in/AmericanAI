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
export type BridgePermission = "models" | "reports";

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
} as const;
