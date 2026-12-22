/**
 * External agents (src-tauri commands/ext_agents.rs over aai-extagent):
 * vendor coding-agent CLIs signed in with the owner's own account through the
 * vendor's CLI, or run with an API key. Sign-in only ever happens in the
 * vendor's own CLI window. Usage left is shown only as the CLI itself
 * reported it during a run (`ext-usage.ts`), otherwise "not available". Same mirroring rules as `api.ts` (snake_case, `Option` as null).
 */
import { call, type IsoDateTime } from "./api";
import type { ObservedUsage } from "./ext-usage";

export type AuthMode = "vendor_login" | "api_key";
/** `Allowance` (serde tag `status`). */
export type Allowance = { status: "allowed" } | { status: "not_allowed"; reason: string } | { status: "unclear"; reason: string };

export interface ExtAgentSpec {
  id: string;
  display_name: string;
  executable: string;
  args: string[];
  auth: {
    mode: AuthMode;
    vendor_login: Allowance;
    api_key: Allowance;
    terms_source: string;
    login: { args: string[]; instructions: string } | null;
    [key: string]: unknown;
  };
  run_style: "headless" | "visible_terminal_only";
  sandbox_notes: string;
  /** A further account of the app with this id; managed under Connect an AI. */
  account_of?: string;
  [key: string]: unknown;
}

export interface Detection {
  agent_id: string;
  installed: boolean;
  path: string | null;
  version: string | null;
  problem: string | null;
}

/** `ConnectionStatus` (serde tag `state`). */
export type ConnectionStatus =
  | { state: "signed_in" }
  | { state: "not_signed_in" }
  | { state: "key_set" }
  | { state: "key_not_set" }
  | { state: "cli_missing"; looked_for: string }
  | { state: "not_allowed_by_vendor_terms"; mode: AuthMode; reason: string }
  | { state: "unclear_ask_vendor"; mode: AuthMode; reason: string }
  | { state: "visible_terminal_only" }
  | { state: "unknown"; reason: string };

/** `aai_app::ext_agents::ExtAgentView`. */
export interface ExtAgentView {
  spec: ExtAgentSpec;
  saved: boolean;
  enabled: boolean;
  /** Account-based (your own subscription) or API access. */
  access: "account" | "api_key";
  /** A run may use the owner's own sign-in, account and plan; only the owner sets it up. */
  owners_sign_in: boolean;
  /** Whether it can change files in a task, and who limits it (aai-extagent `FileWork`). */
  file_work: "limited" | "own_rules" | "refused" | "unknown";
  /** You sign in to it, and its maker documents no way to keep several accounts apart. */
  one_account: boolean;
  detection: Detection;
  connection: ConnectionStatus;
  /** What the CLI last reported about its usage windows; null when it never did. */
  usage: ObservedUsage | null;
  quota_note: string;
  warnings: string[];
}

export interface StoredExtAgent {
  spec: ExtAgentSpec;
  digest: string;
  enabled: boolean;
  updated_at: IsoDateTime;
}

export interface LoginWindow {
  agent_id: string;
  pid: number;
  instructions: string;
}

/** `ApprovalRecord`: a launch waiting for the owner. `reason` states the trust boundary. */
export interface ExtApproval {
  id: string;
  company_id: string;
  spec_id: string;
  scope: "spec" | "launch";
  /** The task of a single launch; empty for a first use. */
  launch_ref: string;
  employee_id: string;
  state: "pending" | "approved" | "rejected";
  reason: string;
  created_at: IsoDateTime;
}

/** `aai_app::ext_agents::ExtAgentRepo`. */
export interface ExtAgentRepo {
  repository_id: string;
  /** `owner/name`. */
  name: string;
  /** Worktrees for external runs are made from the local clone. */
  has_local_clone: boolean;
  /** The owner trusts its repository configuration to be loaded by an external agent. */
  trusted: boolean;
}

export const extAgentsApi = {
  list: () => call<ExtAgentView[]>("ext_agents_list"),
  status: (id: string) => call<ExtAgentView>("ext_agent_status", { id }),
  save: (spec: ExtAgentSpec) => call<StoredExtAgent>("ext_agent_save", { spec }),
  setEnabled: (id: string, enabled: boolean) => call<StoredExtAgent>("ext_agent_set_enabled", { id, enabled }),
  remove: (id: string) => call<boolean>("ext_agent_remove", { id }),
  openLogin: (id: string) => call<LoginWindow>("ext_agent_open_login", { id }),
  approvals: () => call<ExtApproval[]>("ext_agent_approvals"),
  /** First uses the owner said no to that still hold. */
  refusals: () => call<ExtApproval[]>("ext_agent_refusals"),
  /** Asks the refused question again; allows nothing by itself. */
  askAgain: (id: string) => call<ExtApproval>("ext_agent_ask_again", { id }),
  decide: (id: string, approve: boolean) => call<ExtApproval>("ext_agent_decide", { id, approve }),
  repos: (companyId: string) => call<ExtAgentRepo[]>("ext_agent_repos", { companyId }),
  setRepoTrusted: (companyId: string, repositoryId: string, trusted: boolean) =>
    call<null>("ext_agent_set_repo_trusted", { companyId, repositoryId, trusted }),
  staffing: (employeeId: string) => call<string | null>("ext_agent_staffing", { employeeId }),
  /** Lets the employee change files; answers how many held tasks went on. */
  allowFiles: (employeeId: string) => call<number>("ext_agent_allow_files", { employeeId }),
  setStaffing: (employeeId: string, agentId: string | null) => call<null>("ext_agent_set_staffing", { employeeId, agentId }),
};
