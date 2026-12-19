/**
 * Missing prerequisites: a tool a project needs (Rust, the .NET 8 SDK, Node,
 * PowerShell, Git) that is not installed on this computer, and the request to
 * have an employee install it.
 *
 * These mirror the serde JSON of crates/aai-projectkit/src/install/mod.rs
 * (snake_case, string UUIDs, RFC 3339 UTC times; `Option` fields arrive as
 * `null`, never absent). Checked against crates/aai-projectkit/WIRING.md and
 * docs/development/INTEGRATION_PLAN.md section 7.7.
 */

/** One tool that a project needs and that is not installed. */
export interface MissingPrereq {
  /** Stable id, for example "rust" or "dotnet-sdk-8". */
  id: string;
  /** Display name, for example "Rust" or ".NET 8 SDK". */
  name: string;
  /** What needs it, in plain words, for example "AmericasM's checks use cargo". */
  needed_by: string;
  /** Package that will be installed, for example "Rustlang.Rustup". */
  package: string;
  /** Who publishes the package, for example "Rust Foundation". */
  publisher: string;
  /** The exact command that will run without accepting the licence, for example "winget install --id Rustlang.Rustup -e --source winget". */
  command: string;
  /**
   * The exact command that will run when the owner ticks "I accept the
   * licence terms" (`InstallRecipe::command(true)`: adds
   * `--accept-package-agreements --accept-source-agreements`). Proposed
   * backend field; while it is absent the popup appends those flags itself
   * (`commandFor` in logic.ts).
   */
  command_with_licence?: string | null;
  /** Where the install recipe came from, so the owner can check it. Shown as text, never followed. */
  recipe_source_url: string;
  /** winget is present on this computer, so the command above can run. */
  winget_available: boolean;
  /** The publisher's official download page, offered when winget is not available. */
  fallback_url?: string | null;
  /** The owner chose "Remind me later" until this time (ISO-8601). Absent or past: show it. */
  dismissed_until?: string | null;
}

/** Who should install it. */
export type Assignee =
  /** The company's boss decides who does it (the default). */
  | { kind: "boss" }
  /** This employee does it. */
  | { kind: "employee"; employee_id: string };

/** An employee offered in the "Who installs it" list. */
export interface AssigneeOption {
  employee_id: string;
  name: string;
  /** Plain-language role, for example "CEO" or "Engineer". */
  role_label: string;
  /** This employee is the company boss (shown in the default entry, not repeated in the list). */
  is_boss: boolean;
  /** May run installs (permission preset allows commands). */
  can_install: boolean;
  /** Why not, when `can_install` is false. */
  reason?: string | null;
}

/** The backend accepted the request. Nothing has been installed yet. */
export interface InstallRequest {
  request_id: string;
  prereq_id: string;
  assignee: Assignee;
  accept_licence: boolean;
  /** ISO-8601. */
  requested_at: string;
}

/**
 * waiting: the employee has not started yet.
 * installing: the command is running.
 * installed: the backend checked that the tool now runs (terminal).
 * failed: it did not install (terminal).
 */
export type InstallState = "waiting" | "installing" | "installed" | "failed";

export interface InstallStatus {
  request_id: string;
  prereq_id: string;
  state: InstallState;
  /** Who is doing it, once known (the boss may hand it on). */
  assignee_name?: string | null;
  /** Installed version, as reported by the tool itself. Only with "installed". */
  version?: string | null;
  /** One-line reason. Only with "failed". */
  error?: string | null;
  /** Full output (installer log, exit code), shown behind "Show details". */
  details?: string | null;
  /** ISO-8601; a status older than the one shown is ignored. */
  updated_at: string;
}

/**
 * Everything the popup needs from the outside world. Passed in as a prop so
 * the popup has no knowledge of Tauri commands; see README.md for wiring.
 * The Tauri command of each method is in its comment
 * (docs/development/INTEGRATION_PLAN.md section 3.6). The company is never
 * sent from here: `prereqs_list_missing` remembers which company owns the
 * repository each tool is missing for, and the two commands that need a
 * `CompanyId` look it up by `prereq_id`.
 */
export interface PrereqApi {
  /** `prereqs_list_missing`: tools missing for the repositories selected for agents, most needed first. */
  listMissingPrereqs(): Promise<MissingPrereq[]>;
  /** `prereqs_request_install`: ask the boss or an employee to install it. Resolves when the request is recorded, not when it is installed. */
  requestInstall(prereqId: string, assignee: Assignee, acceptLicence: boolean): Promise<InstallRequest>;
  /** `prereqs_install_status` */
  installStatus(requestId: string): Promise<InstallStatus>;
  /** `prereqs_dismiss`: "Remind me later": do not offer it again before `until` (ISO-8601, at most 30 days ahead). Kept in memory for the session. */
  dismissPrereq(prereqId: string, until: string): Promise<void>;
  /** `prereqs_list_assignees`: employees who could be asked, for the company that owns the project needing it. */
  listAssignees(prereqId: string): Promise<AssigneeOption[]>;
  /** `prereqs_open_download_page`: open the prerequisite's official download page (`fallback_url`) in the default browser. Downloads nothing. */
  openDownloadPage(prereqId: string): Promise<void>;
}
