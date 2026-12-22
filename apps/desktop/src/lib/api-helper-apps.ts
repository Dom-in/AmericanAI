/**
 * Helper apps: Claude Code, Codex CLI, Git and the project tools
 * (aai-projectkit helper; src-tauri commands/helper_apps.rs). Nothing is installed or updated without a click:
 * `start` sends back the `consent` of the offer that was on screen, and the
 * backend refuses anything else. Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

export type HelperAppId = "claude-code" | "codex" | "git" | "node" | "rust" | "pwsh" | "dotnet-sdk-8";
export type HelperAction = "install" | "update";
/** Whom a copy is for. "everyone": Windows asks for administrator permission after the click. */
export type HelperScope = "user" | "everyone";
/** Who can install an update: a button here, a button here and then Windows' question, the app itself, an administrator, a button here once AmericanAI no longer runs as administrator, or the way it was installed. */
export type UpdateRoute = "here" | "here_asking_windows" | "itself" | "needs_admin" | "start_normally" | "elsewhere";

export interface InstalledApp {
  /** Null when the version could not be read; `problem` says why. */
  version: string | null;
  path: string;
  via: "winget" | "npm" | "publisher" | "user" | "all_users" | "other";
  update_route: UpdateRoute;
  problem: string | null;
}

/** serde `tag = "state"`. */
export type UpdateState =
  | { state: "unknown"; problem: string | null }
  | { state: "up_to_date"; version: string; checked_at: IsoDateTime }
  | { state: "available"; from: string; to: string; checked_at: IsoDateTime };

export interface HelperOffer {
  action: HelperAction;
  scope: HelperScope;
  command: string;
  consent: string;
}

export type HelperFailure =
  | "checksum_mismatch"
  | "no_network"
  | "in_use"
  | "another_install"
  | "declined_in_installer"
  | "blocked_by_policy"
  | "restart_needed"
  | "no_update_found"
  | "timed_out"
  | "not_working"
  | "version_unchanged"
  | "other";

/** "finishing": stopped or timed out, but Windows' installer may still be replacing files, so new work waits. */
export type HelperJobState = "running" | "checking" | "finishing" | "done" | "failed" | "cancelled";

export interface HelperJob {
  id: string;
  app_id: HelperAppId;
  action: HelperAction;
  scope: HelperScope;
  state: HelperJobState;
  /** Also set on a cancelled job whose installer finished all the same. */
  version: string | null;
  /** Also set on a cancelled job when the owner said no to Windows' question. */
  failure: HelperFailure | null;
  details: string | null;
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
}

export interface HelperApp {
  id: HelperAppId;
  name: string;
  publisher: string;
  package: string;
  download_host: string;
  official_url: string;
  terms_url: string;
  /** Extra packages that are not installed, because they need administrator rights. */
  left_out: string[];
  may_ask_admin: boolean;
  /** Whom Windows names when it asks for permission, when that is known. */
  signer: string | null;
  winget_available: boolean;
  installed: InstalledApp | null;
  update: UpdateState;
  /** What a click can do now; null when there is nothing to do here. */
  offer: HelperOffer | null;
  job: HelperJob | null;
}

export const helperAppsApi = {
  /** Looks at this computer only. */
  list: () => call<HelperApp[]>("helper_apps_list"),
  /** Asks winget which versions are published. Installs nothing. */
  check: () => call<HelperApp[]>("helper_apps_check"),
  job: (appId: HelperAppId) => call<HelperJob | null>("helper_app_job", { appId }),
  start: (appId: HelperAppId, offer: HelperOffer) => call<HelperJob>("helper_app_start", { appId, action: offer.action, consent: offer.consent }),
  cancel: (jobId: string) => call<void>("helper_app_cancel", { jobId }),
  openPage: (appId: HelperAppId, page: "official" | "terms") => call<void>("helper_app_open_page", { appId, page }),
};
