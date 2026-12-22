/**
 * Repositories: which connected repositories agents work on, the work branch,
 * "Keep up to date", branch creation, CI status of agent PRs and the project
 * setup that mirrors a repository's CI locally.
 *
 * These types mirror the serde JSON of four crates (snake_case fields, ids as
 * strings, times as ISO-8601 UTC strings):
 *
 * - crates/aai-reposync  (model.rs, branches.rs, outcome.rs)
 * - crates/aai-ciwatch   (model.rs)
 * - crates/aai-projectkit (profile.rs, plan/mod.rs, source.rs, workflow/,
 *   store.rs, buildres.rs, prereq/mod.rs)
 * - crates/aai-git       (accounts.rs; read-only here)
 *
 * Checked against the crates and their WIRING.md files, and against
 * docs/development/INTEGRATION_PLAN.md section 7.6. Types no crate defines
 * (the `ProjectSetupView` the app composes, the connect input, stale-branch
 * cleanup) are marked "PROPOSED".
 */

export type IsoDateTime = string;
export type RepositoryId = string;
export type EmployeeId = string;
export type TaskId = string;
export type GitAccountId = string;

// ---- aai-git (read-only) ---------------------------------------------------------

export type ProviderKind = "github" | "gitlab" | "gitea" | "forgejo" | "bitbucket";

/** `aai_git::GitAccount`. The token never leaves the backend. */
export interface GitAccount {
  id: GitAccountId;
  provider: ProviderKind;
  display_name: string;
  auth_kind: "personal_access_token";
  base_url: string | null;
  login: string | null;
  has_token: boolean;
  enabled: boolean;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** The fields of `aai_git::ConnectedRepo` this screen uses. */
export interface ConnectedRepo {
  id: RepositoryId;
  account_id: GitAccountId | null;
  /** The company that works in it; null until the owner chooses. */
  company_id: string | null;
  project_id: string | null;
  owner: string;
  name: string;
  default_branch: string;
  local_path: string | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/**
 * PROPOSED: what the "Connect a repository" flow sends. Maps onto
 * `aai_git::NewConnectedRepo` (policy and templates left at their defaults)
 * plus a clone of the repository into `local_path`.
 */
export interface ConnectRepositoryInput {
  account_id: GitAccountId;
  owner: string;
  name: string;
  /** Folder the repository is cloned into; agents' worktrees are made from it. */
  local_path: string;
  /** `true`: AmericanAI opens pull requests by itself (the owner's standing permission); `false`: it prepares them. */
  open_pull_requests: boolean;
  /** The company that works in it; may be left out while there is only one. */
  company_id?: string;
  /** One project of that company, when only it uses the repository. */
  project_id?: string;
}

/** `RepoFinishChoice` (aai-app repos/finish.rs): what happens with finished work. */
export interface FinishChoice {
  repository_id: RepositoryId;
  /** `owner/name`. */
  repository: string;
  opens_itself: boolean;
  /** False until a person chose; until then pull requests are only prepared. */
  chosen: boolean;
  chosen_at: string | null;
  /** "Employees may work here". */
  selected: boolean;
  /** Without an account there are no pull requests. */
  has_account: boolean;
  work_branch: string;
}

/** `PullRequestView` (aai-app repos/proposals.rs): a pull request prepared from a task's work. */
export interface PreparedPullRequest {
  id: string;
  repository_id: RepositoryId;
  /** `owner/name`. */
  repository: string;
  branch: string;
  task_id: string | null;
  employee_id: string | null;
  employee: string | null;
  base_branch: string;
  head_commit: string;
  title: string;
  body: string;
  files: { path: string; added: number; deleted: number }[];
  /** `ready` waits for a click, `open` is on the host as it is, `blocked` was refused by the repository's rules. */
  state: "ready" | "open" | "blocked";
  /** Why it was not opened (English), when something stood in the way. */
  problem: string | null;
  /** Set once it was opened; with `ready`, new work waits to be added to it. */
  pr_number: number | null;
  pr_url: string | null;
  created_at: string;
  updated_at: string;
  /** The merge card follows it; false for a fork's pull request. */
  tracked: boolean;
  merged: boolean;
  closed: boolean;
}

/** A company the owner can choose, with its projects. */
export interface CompanyRef {
  id: string;
  name: string;
  projects: { id: string; name: string }[];
}

/** `aai_app::repos::RepositoryHold`: unfinished work in a repository. */
export interface RepositoryHold {
  task_id: TaskId;
  title: string;
}

/** `aai_app::repos::RepositoryAssignment`. Nothing changed while `held_by` names work. */
export interface RepositoryAssignment {
  repository: ConnectedRepo;
  held_by: RepositoryHold[];
  /** Tasks that waited for a repository and started again. */
  started: TaskId[];
}

/** `aai_app::repos::RepositoryForgotten`. Nothing changed while `held_by` names work. */
export interface RepositoryForgotten {
  held_by: RepositoryHold[];
}

// ---- aai-reposync ---------------------------------------------------------------

export type UpdateStrategy = "rebase" | "merge";

/** `RemoteMode`, internally tagged by `mode`. */
export type RemoteMode =
  | { mode: "direct" }
  | { mode: "fork"; upstream_remote: string; upstream_url: string | null };

export interface HumanActor {
  user: string;
  session: string;
}

export interface RepoSyncSettings {
  repository_id: RepositoryId;
  selected_for_agents: boolean;
  keep_up_to_date: boolean;
  /** `null` = the repository's default branch. */
  work_branch: string | null;
  mode: RemoteMode;
  interval_seconds: number;
  strategy: UpdateStrategy;
  allow_new_branches: boolean;
  /** Variables: `{employee}`, `{task-slug}`, `{task-id}`. */
  branch_pattern: string;
  updated_by: HumanActor | null;
  updated_at: IsoDateTime | null;
}

/**
 * `SettingsPatch`: a missing field is left as it is.
 *
 * `work_branch` follows what the backend really does: absent = leave it,
 * a name = use that branch, `""` = back to the repository's default branch
 * (`set_settings` trims it and stores `None`). Never send `null`: the patch
 * field is `Option<Option<String>>` without a double-option deserializer, so
 * `null` reads as "absent" and the change would be silently dropped.
 */
export interface SettingsPatch {
  selected_for_agents?: boolean;
  keep_up_to_date?: boolean;
  work_branch?: string;
  mode?: RemoteMode;
  interval_seconds?: number;
  strategy?: UpdateStrategy;
  allow_new_branches?: boolean;
  branch_pattern?: string;
}

export interface OpenAgentBranch {
  branch: string;
  pr_number: number | null;
  employee_id: EmployeeId | null;
  base_branch: string;
}

export interface WorkBranchPreview {
  repository_id: RepositoryId;
  from: string;
  to: string;
  exists_on_remote: boolean;
  open_on_previous: OpenAgentBranch[];
}

export interface SettingsChange {
  repository_id: RepositoryId;
  repository: string;
  actor: HumanActor;
  before: RepoSyncSettings;
  after: RepoSyncSettings;
  left_on_previous_branch: OpenAgentBranch[];
  resumed_polling: boolean;
  at: IsoDateTime;
}

export interface RetargetConfirmation {
  repository_id: RepositoryId;
  actor: HumanActor;
  to: string;
  branches: OpenAgentBranch[];
  at: IsoDateTime;
}

export interface PollState {
  last_checked_at: IsoDateTime | null;
  last_seen_sha: string | null;
  last_synced_sha: string | null;
  last_synced_at: IsoDateTime | null;
  next_check_at: IsoDateTime | null;
  consecutive_failures: number;
  auth_failures: number;
  last_error: string | null;
  stopped_at: IsoDateTime | null;
  stopped_reason: string | null;
}

/** A row of the Repositories screen (`RepoSyncView`). */
export interface RepoSyncView {
  repository_id: RepositoryId;
  full_name: string;
  /** Where it is hosted; null for a repository on this computer only. Absent in older answers. */
  provider?: ProviderKind | null;
  /** The company that works in it; null until the owner chooses. */
  company_id: string | null;
  project_id: string | null;
  default_branch: string;
  /** The effective work branch. */
  work_branch: string;
  has_local_clone: boolean;
  settings: RepoSyncSettings;
  state: PollState;
  pending_conflicts: number;
  stale_branches: number;
}

export interface StaleBranch {
  branch: string;
  pr_number: number | null;
  /** `merged` or `closed`. */
  pr_state: string;
  employee_id: EmployeeId | null;
  on_remote: boolean;
  local: boolean;
  has_active_worktree: boolean;
}

/**
 * `aai_reposync::CleanupRequest`: the owner asked to delete stale branches.
 * aai-reposync never deletes a branch itself; the request goes into the
 * repository approval queue (`RepoApproval`) and is carried out when a person
 * approves it there. `requestCleanup` stays optional so an adapter without it
 * keeps the stale list read-only.
 */
export interface CleanupRequest {
  request_id: string;
  branches: string[];
  /** `pending_approval` until the owner approves it in Reviews; `approved` when the session already authorised it. */
  status: "pending_approval" | "approved";
}

/** `aai_reposync::BranchCleanup`: what an approved cleanup did to one branch. */
export interface BranchCleanup {
  branch: string;
  local_deleted: boolean;
  remote_deleted: boolean;
  /** Still on the remote: the deletion failed (the reason is in `skipped`). */
  remote_left: boolean;
  skipped: string | null;
}

/** `aai_reposync::CleanupResult` (the fields the screen reads). */
export interface CleanupResult {
  request_id: string;
  repository_id: RepositoryId;
  branches: BranchCleanup[];
  at: IsoDateTime;
}

/** `aai_app::repos::RepoApproval`: a push or cleanup repository sync wants a person to approve. */
export interface RepoApproval {
  id: string;
  kind: "push" | "cleanup";
  repository_id: RepositoryId;
  /** Plain text; branch names in it come from the repository. */
  summary: string;
  subject: unknown;
  status: "pending" | "approved" | "rejected" | "used";
  requested_at: IsoDateTime;
  decided_by: string | null;
  decided_at: IsoDateTime | null;
}

/** `aai_app::repos::RepoApprovalOutcome`: the decision, and the cleanup or sync it started. */
export interface RepoApprovalOutcome {
  approval: RepoApproval;
  cleanup: CleanupResult | null;
  sync: SyncRun | null;
  follow_up_error: string | null;
}

export type PushPlan = { kind: "none" } | { kind: "plain" } | { kind: "force_with_lease"; expected: string };

/** `BranchClass`, internally tagged by `class`. */
export type BranchClass =
  | { class: "up_to_date" }
  | { class: "fast_forward" }
  | { class: "clean_rebase" }
  | { class: "conflicts"; files: string[] }
  | { class: "busy"; reason: string }
  | { class: "not_agent_owned"; reason: string }
  | { class: "needs_owner"; reason: string }
  | { class: "lease_mismatch"; expected: string; found: string }
  | { class: "push_blocked"; reason: string }
  | { class: "needs_approval" }
  | { class: "other_base"; base: string }
  | { class: "pending_retarget"; from: string; to: string };

export interface BranchPlan {
  branch: string;
  worktree_id: string | null;
  worktree_path: string | null;
  employee_id: EmployeeId | null;
  task_id: TaskId | null;
  pr_number: number | null;
  head: string | null;
  remote_head: string | null;
  class: BranchClass;
  push: PushPlan;
}

export type WorkBranchSync =
  | { class: "up_to_date" }
  | { class: "fast_forward"; from: string; to: string; push_to_fork: boolean }
  | { class: "blocked"; reason: string };

/** "What would happen now" (`RepoSync::preview`). */
export interface SyncPlan {
  repository_id: RepositoryId;
  settings: RepoSyncSettings;
  base_branch: string;
  base_ref: string;
  base_sha: string;
  strategy: UpdateStrategy;
  branches: BranchPlan[];
  work_branch_sync: WorkBranchSync;
  stale_branches: StaleBranch[];
  generated_at: IsoDateTime;
}

export type TaskReason =
  | { kind: "conflicts"; files: string[] }
  | { kind: "lease_failed"; expected: string; found: string }
  | { kind: "no_worktree" };

export type UpdateKind = "fast_forward" | "rebased" | "merged";

/** `Outcome`, internally tagged by `outcome`. */
export type Outcome =
  | { outcome: "up_to_date" }
  | { outcome: "updated"; how: UpdateKind; head: string; pushed: boolean }
  | { outcome: "deferred"; reason: string }
  | { outcome: "rebase_task"; reason: TaskReason; task_id: TaskId; created: boolean }
  | { outcome: "awaiting_approval"; request: string }
  | { outcome: "blocked"; reason: string }
  | { outcome: "not_agent_owned"; reason: string }
  | { outcome: "failed"; error: string };

export interface BranchOutcome {
  branch: string;
  pr_number: number | null;
  employee_id: EmployeeId | null;
  worktree_id: string | null;
  outcome: Outcome;
}

export interface SyncRun {
  id: string;
  repository_id: RepositoryId;
  trigger: "schedule" | "manual";
  base_branch: string;
  base_sha: string;
  strategy: UpdateStrategy;
  settings: RepoSyncSettings;
  started_at: IsoDateTime;
  finished_at: IsoDateTime;
  outcomes: BranchOutcome[];
}

// ---- aai-ciwatch ----------------------------------------------------------------

export type CiState = "unknown" | "none" | "pending" | "passed" | "failed" | "cancelled" | "infrastructure" | "action_required" | "partly_read";

export interface FlakyRecord {
  head_sha: string;
  run_id: number;
  job: string;
  step: string;
  detected_at: IsoDateTime;
}

/** Per-PR CI status (`PrCiStatus`). */
export interface PrCiStatus {
  repository_id: RepositoryId;
  pr_number: number;
  employee_id: EmployeeId;
  head_sha: string | null;
  state: CiState;
  /** `job › step` and external checks. Repository data: plain text only. */
  failing: string[];
  fix_task: TaskId | null;
  attempts: number;
  max_attempts: number;
  owner_notified_at: IsoDateTime | null;
  possibly_flaky: FlakyRecord[];
  closed: boolean;
  last_checked_at: IsoDateTime | null;
  next_check_at: IsoDateTime | null;
  last_error: string | null;
}

/** `WatchSettings`: the owner's CI-watch switch per repository (default off, 3 attempts). */
export interface CiWatchSettings {
  enabled: boolean;
  /** 1 to 10. */
  max_fix_attempts: number;
}

// ---- aai-projectkit -------------------------------------------------------------

/** "derived from file:line". */
export interface SourceRef {
  file: string;
  line: number;
}

export interface Sourced<T> {
  value: T;
  source: SourceRef;
}

export type HostOs = "windows" | "linux" | "macos";

export interface CargoWorkspace {
  manifest: string;
  is_workspace: boolean;
  members: number;
  rust_version: string | null;
  edition: string | null;
}

export interface DotnetInfo {
  projects: string[];
  project_count: number;
  target_frameworks: string[];
  global_json_sdk: string | null;
}

export type NodeManager = "npm" | "pnpm" | "yarn" | "bun";

export interface NodePackage {
  dir: string;
  manager: NodeManager;
  engines_node: string | null;
}

export interface PythonInfo {
  markers: string[];
  py_files: number;
}

export interface Toolchains {
  cargo: CargoWorkspace | null;
  rust_toolchain: Sourced<string> | null;
  dotnet: DotnetInfo | null;
  node: NodePackage[];
  lua_files: number;
  python: PythonInfo | null;
  docker: string[];
  powershell_scripts: number;
  walk_capped: boolean;
}

export interface BranchInfo {
  default_branch: string | null;
  contribution_branch: Sourced<string> | null;
}

export interface CommitConvention {
  style: "conventional" | "freeform";
  template: Sourced<string> | null;
  example: string | null;
  scope: "optional" | "expected";
  types: string[];
  history_match_percent: number | null;
  evidence: string[];
}

export interface CodeOwnerRule {
  pattern: string;
  owners: string[];
  line: number;
}

export interface FolderLicence {
  folder: string;
  licence: string;
  source: SourceRef;
}

export interface ProjectProfile {
  toolchains: Toolchains;
  branches: BranchInfo;
  commit_convention: CommitConvention;
  pr_templates: string[];
  codeowners: { file: string; rules: CodeOwnerRule[] } | null;
  licences: FolderLicence[];
  contribution_rules: Sourced<string>[];
  style_rules: Sourced<string>[];
  setup_commands: Sourced<string>[];
  contributing_file: string | null;
  notes: string[];
}

export type StepShell = "direct" | "pwsh" | "power_shell" | "bash" | "sh" | "cmd";
export type StepKind = "format" | "lint" | "build" | "test" | "validate" | "other";

/** `plan::Trigger`, internally tagged by `when`. */
export type StepTrigger = { when: "always" } | { when: "paths_changed"; globs: string[] } | { when: "manual" };

export interface CheckStep {
  id: string;
  title: string;
  command: string;
  shell: StepShell;
  env: Record<string, string>;
  working_directory: string | null;
  trigger: StepTrigger;
  kind: StepKind;
  enabled: boolean;
  needs_review: string | null;
  sources: SourceRef[];
  test_args: string[];
}

export type PrereqKind =
  | { kind: "rust"; toolchain: string | null; components: string[]; targets: string[] }
  | { kind: "dotnet"; version: string | null }
  | { kind: "node"; version: string | null }
  | { kind: "python"; version: string | null }
  | { kind: "java"; version: string | null }
  | { kind: "go"; version: string | null }
  | { kind: "other"; action: string };

export interface CiPrereq {
  kind: PrereqKind;
  source: SourceRef;
}

export interface SkippedCi {
  what: string;
  reason: string;
  source: SourceRef;
}

export interface CheckPlan {
  version: number;
  host: HostOs;
  steps: CheckStep[];
  prerequisites: CiPrereq[];
  skipped: SkippedCi[];
  notes: string[];
}

/** `buildres::BuildSettings`: per-repository build limits. */
export interface BuildSettings {
  /** Shared build output folder (CARGO_TARGET_DIR) for every worktree; absolute. `null` = inside each worktree. */
  target_dir: string | null;
  /** Builds/tests of this repository at the same time, across employees: 1 to 16 (`u32`). */
  max_parallel_builds: number;
  /** A build is refused with less free space than this: whole GB, 0 to 4096 (`u32`). */
  min_free_disk_gb: number;
}

/** `store::PlanRecord`: the stored plan of a repository. */
export interface PlanRecord {
  /** The plan in force: the owner's edit if there is one, else the detected plan. */
  effective: CheckPlan;
  detected: CheckPlan;
  owner_edited: boolean;
  /** Detection changed since the owner's edit. */
  detected_differs: boolean;
  /** Sent back with a save; a stale revision is refused with `conflict`. */
  revision: number;
  updated_by: string;
  updated_at: IsoDateTime;
}

/** `prereq::PrereqStatus`: one tool the project needs, found or not. */
export interface PrereqStatus {
  /** Stable id: `rust`, `rust-clippy`, `rust-rustfmt`, `dotnet-sdk-8` (any major), `node`, `pwsh`, `git`. */
  id: string;
  name: string;
  /** Why the project needs it, for example "CI sets up .NET 8". */
  needed_by: string;
  /** Version the project asks for, when it names one. */
  required: string | null;
  /** Version found on this computer; `null` when not installed. */
  found: string | null;
  ok: boolean;
  /** Plain-words state or fix. */
  message: string;
}

/** `prereq::PrereqReport`. */
export interface PrereqReport {
  items: PrereqStatus[];
  winget_available: boolean;
}

/**
 * PROPOSED (`ProjectSetupView`, composed in aai-app from `ProjectStore::profile`,
 * `plan`, `build_settings` and `check_prerequisites`): everything the
 * Project setup tab shows, in one read. `profile`, `plan`, `prereqs` and
 * `detected_at` are `null` until the repository has been detected.
 */
export interface ProjectSetupView {
  repository_id: RepositoryId;
  profile: ProjectProfile | null;
  plan: PlanRecord | null;
  build: BuildSettings;
  /** Free space on the build folder's drive now (whole GB), when it could be read. */
  free_disk_gb: number | null;
  prereqs: PrereqReport | null;
  detected_at: IsoDateTime | null;
}

// ---- Others ---------------------------------------------------------------------

export interface EmployeeRef {
  id: EmployeeId;
  name: string;
}

/**
 * Everything the screen needs from the outside world. Passed in as a prop so
 * the screen has no knowledge of Tauri commands; see README.md for wiring.
 * The acting person is never sent from here: the backend takes it from the
 * session, as approval commands do. The Tauri command of each method is in
 * its comment (docs/development/INTEGRATION_PLAN.md section 3.6).
 */
export interface RepositoriesApi {
  // aai-reposync
  /** `repo_sync_list` */
  listRepositories(): Promise<RepoSyncView[]>;
  /** `repo_sync_remote_branches` */
  remoteBranches(repositoryId: RepositoryId): Promise<string[]>;
  /** `repo_sync_work_branch_preview` */
  previewWorkBranch(repositoryId: RepositoryId, to: string): Promise<WorkBranchPreview>;
  /** `repo_sync_settings_set` */
  setSettings(repositoryId: RepositoryId, patch: SettingsPatch): Promise<SettingsChange>;
  /** `repo_sync_confirm_retarget` */
  confirmRetarget(repositoryId: RepositoryId, branches: string[]): Promise<RetargetConfirmation>;
  /** `repo_sync_agent_branches`: agent branches/PRs of the repository, on any base (needs the new public `RepoSync::agent_branches`). */
  agentBranches(repositoryId: RepositoryId): Promise<OpenAgentBranch[]>;
  /** `repo_sync_stale_branches` */
  staleBranches(repositoryId: RepositoryId): Promise<StaleBranch[]>;
  /** `repo_sync_request_cleanup`: files an approval item; deletes nothing. Leave it out and the clean-up buttons are hidden. */
  requestCleanup?(repositoryId: RepositoryId, branches: string[]): Promise<CleanupRequest>;
  /** `repo_sync_approvals`: pushes and cleanups waiting for a person, then recent decisions. */
  approvals?(repositoryId: RepositoryId, limit: number): Promise<RepoApproval[]>;
  /** `repo_sync_approval_decide`: an approved cleanup is carried out, an approved push made by a sync. */
  decideApproval?(approvalId: string, approve: boolean): Promise<RepoApprovalOutcome>;
  /** `repo_sync_preview` */
  previewSync(repositoryId: RepositoryId): Promise<SyncPlan>;
  /** `repo_sync_now` */
  syncNow(repositoryId: RepositoryId): Promise<SyncRun>;
  /** `repo_sync_history` */
  syncHistory(repositoryId: RepositoryId, limit: number): Promise<SyncRun[]>;
  // aai-ciwatch
  /** `ci_watch_status` */
  ciStatuses(repositoryId: RepositoryId): Promise<PrCiStatus[]>;
  /** `ci_watch_settings_get` */
  ciWatchSettings(repositoryId: RepositoryId): Promise<CiWatchSettings>;
  /** `ci_watch_settings_set` (owner only, audited; the backend returns nothing, so read again if needed). */
  setCiWatchSettings(repositoryId: RepositoryId, settings: CiWatchSettings): Promise<void>;
  // aai-projectkit
  /** `project_setup_get` */
  projectSetup(repositoryId: RepositoryId): Promise<ProjectSetupView>;
  /** `project_setup_detect` */
  detectProject(repositoryId: RepositoryId): Promise<ProjectSetupView>;
  /** `project_plan_save`: `revision` is the `PlanRecord.revision` the edit started from; a stale one fails with code `conflict`. */
  saveCheckPlan(repositoryId: RepositoryId, plan: CheckPlan, revision: number): Promise<PlanRecord>;
  /** `project_plan_reset`: drop the owner's edit, the detected plan takes effect again. */
  resetCheckPlan(repositoryId: RepositoryId): Promise<PlanRecord>;
  /** `project_build_settings_set` (the command saves, then reads back). */
  saveBuildSettings(repositoryId: RepositoryId, build: BuildSettings): Promise<BuildSettings>;
  // aai-git
  /** `git_accounts_list` */
  listAccounts(): Promise<GitAccount[]>;
  /** `git_connect_repository` (clones, then connects with default policy and templates). */
  connectRepository(input: ConnectRepositoryInput): Promise<ConnectedRepo>;
  /** `repo_finish_choices` */
  finishChoices(): Promise<FinishChoice[]>;
  /** `repo_finish_choice_set` (owner only, audited). */
  setFinishChoice(repositoryId: RepositoryId, opensItself: boolean): Promise<FinishChoice>;
  /** `repo_pull_requests` */
  pullRequests(repositoryId: RepositoryId): Promise<PreparedPullRequest[]>;
  /** `task_pull_requests` */
  taskPullRequests(taskId: string): Promise<PreparedPullRequest[]>;
  /** `pull_request_open`: pushes the branch and opens or updates the pull request. `commit` is the shown one; newer work is refused. */
  openPullRequest(id: string, commit: string): Promise<PreparedPullRequest>;
  /** `git_repository_assign` (owner only, audited). */
  assignRepository(repositoryId: RepositoryId, companyId: string, projectId: string | null): Promise<RepositoryAssignment>;
  /** `git_repository_forget` (owner only, audited): the app's own records go, no file and nothing on the host. */
  forgetRepository(repositoryId: RepositoryId): Promise<RepositoryForgotten>;
  // organisation
  /** The adapter joins `companies_list` with each company's `projects_list`. */
  listCompanies(): Promise<CompanyRef[]>;
  /** No dedicated command: the adapter maps `org_view` to `{ id, name }`. */
  listEmployees(): Promise<EmployeeRef[]>;
}
