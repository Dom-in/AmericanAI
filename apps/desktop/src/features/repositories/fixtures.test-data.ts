/** Test fixtures only. Never imported by the screen itself. */
import type {
  CheckStep,
  OpenAgentBranch,
  PrCiStatus,
  CheckPlan,
  ProjectSetupView,
  RepoSyncSettings,
  RepoSyncView,
  RepositoriesApi,
  StaleBranch,
  SyncRun,
} from "./types";

export const REPO_ID = "0195d2c8-0000-7000-8000-000000000001";
export const EMP_ADA = "0195d2c8-0000-7000-8000-0000000000a1";
export const EMP_BOB = "0195d2c8-0000-7000-8000-0000000000b2";

export const settings = (over: Partial<RepoSyncSettings> = {}): RepoSyncSettings => ({
  repository_id: REPO_ID,
  selected_for_agents: true,
  keep_up_to_date: true,
  work_branch: "dev",
  mode: { mode: "direct" },
  interval_seconds: 300,
  strategy: "rebase",
  allow_new_branches: true,
  branch_pattern: "ai/{employee}/{task-slug}",
  updated_by: null,
  updated_at: null,
  ...over,
});

export const view = (over: Partial<RepoSyncView> = {}): RepoSyncView => ({
  repository_id: REPO_ID,
  full_name: "example/game-server",
  company_id: "company-1",
  project_id: null,
  default_branch: "main",
  work_branch: "dev",
  has_local_clone: true,
  settings: settings(),
  state: {
    last_checked_at: "2026-12-18T09:55:00Z",
    last_seen_sha: "abcdef1234567890",
    last_synced_sha: "abcdef1234567890",
    last_synced_at: "2026-12-18T09:00:00Z",
    next_check_at: "2026-12-18T10:00:00Z",
    consecutive_failures: 0,
    auth_failures: 0,
    last_error: null,
    stopped_at: null,
    stopped_reason: null,
  },
  pending_conflicts: 2,
  stale_branches: 1,
  ...over,
});

export const branch = (name: string, pr: number | null, base = "dev", employee: string | null = EMP_ADA): OpenAgentBranch => ({
  branch: name,
  pr_number: pr,
  employee_id: employee,
  base_branch: base,
});

export const ci = (pr: number, over: Partial<PrCiStatus> = {}): PrCiStatus => ({
  repository_id: REPO_ID,
  pr_number: pr,
  employee_id: EMP_ADA,
  head_sha: "1234567890abcdef",
  state: "passed",
  failing: [],
  fix_task: null,
  attempts: 0,
  max_attempts: 3,
  owner_notified_at: null,
  possibly_flaky: [],
  closed: false,
  last_checked_at: "2026-12-18T09:50:00Z",
  next_check_at: null,
  last_error: null,
  ...over,
});

export const stale = (name: string, over: Partial<StaleBranch> = {}): StaleBranch => ({
  branch: name,
  pr_number: 7,
  pr_state: "merged",
  employee_id: EMP_BOB,
  on_remote: true,
  local: true,
  has_active_worktree: false,
  ...over,
});

export const step = (id: string, over: Partial<CheckStep> = {}): CheckStep => ({
  id,
  title: `Step ${id}`,
  command: "cargo test --workspace",
  shell: "direct",
  env: {},
  working_directory: null,
  trigger: { when: "always" },
  kind: "test",
  enabled: true,
  needs_review: null,
  sources: [{ file: ".github/workflows/ci.yml", line: 42 }],
  test_args: [],
  ...over,
});

const PLAN: CheckPlan = {
  version: 1,
  host: "windows",
  steps: [step("check-1", { title: "Format", kind: "format", command: "cargo fmt --check" }), step("check-2", { title: "Tests", needs_review: "Runs a script from the repository.", enabled: false })],
  prerequisites: [{ kind: { kind: "dotnet", version: "8.0.x" }, source: { file: ".github/workflows/ci.yml", line: 18 } }],
  skipped: [],
  notes: [],
};

export const SETUP: ProjectSetupView = {
  repository_id: REPO_ID,
  profile: {
    toolchains: {
      cargo: { manifest: "Cargo.toml", is_workspace: true, members: 12, rust_version: "1.85", edition: "2024" },
      rust_toolchain: null,
      dotnet: { projects: ["Tools/Tools.sln"], project_count: 1, target_frameworks: ["net8.0"], global_json_sdk: "8.0.100" },
      node: [],
      lua_files: 340,
      python: null,
      docker: [],
      powershell_scripts: 3,
      walk_capped: false,
    },
    branches: { default_branch: "main", contribution_branch: { value: "dev", source: { file: "CONTRIBUTING.md", line: 12 } } },
    commit_convention: {
      style: "conventional",
      template: { value: "type(scope): what changed", source: { file: "CONTRIBUTING.md", line: 30 } },
      example: "fix(net): drop stale sessions",
      scope: "expected",
      types: ["feat", "fix"],
      history_match_percent: 92,
      evidence: [],
    },
    pr_templates: [],
    codeowners: null,
    licences: [],
    contribution_rules: [{ value: "One change per pull request.", source: { file: "CONTRIBUTING.md", line: 20 } }],
    style_rules: [],
    setup_commands: [],
    contributing_file: "CONTRIBUTING.md",
    notes: [],
  },
  plan: {
    effective: PLAN,
    detected: PLAN,
    owner_edited: false,
    detected_differs: false,
    revision: 1,
    updated_by: "detection",
    updated_at: "2026-12-18T09:00:00Z",
  },
  build: { target_dir: "D:\\Builds\\game-server", max_parallel_builds: 2, min_free_disk_gb: 40 },
  free_disk_gb: 25,
  prereqs: {
    items: [
      { id: "rust", name: "Rust", needed_by: "cargo", required: "1.85", found: "1.86.0", ok: true, message: "Rust 1.86.0 is installed." },
      { id: "dotnet-sdk-8", name: ".NET 8 SDK", needed_by: "CI sets up .NET 8", required: "8.0.x", found: null, ok: false, message: "The .NET 8 SDK is not installed." },
      { id: "rust-clippy", name: "Clippy", needed_by: "cargo clippy", required: null, found: null, ok: false, message: "Run: rustup component add clippy" },
    ],
    winget_available: true,
  },
  detected_at: "2026-12-18T09:00:00Z",
};

export const RUN: SyncRun = {
  id: "run-1",
  repository_id: REPO_ID,
  trigger: "schedule",
  base_branch: "dev",
  base_sha: "fedcba9876543210",
  strategy: "rebase",
  settings: settings(),
  started_at: "2026-12-18T09:00:00Z",
  finished_at: "2026-12-18T09:00:30Z",
  outcomes: [
    { branch: "ai/ada/one", pr_number: 11, employee_id: EMP_ADA, worktree_id: null, outcome: { outcome: "updated", how: "rebased", head: "aaaaaaa1111", pushed: true } },
    { branch: "ai/ada/two", pr_number: 12, employee_id: EMP_ADA, worktree_id: null, outcome: { outcome: "rebase_task", reason: { kind: "conflicts", files: ["src/net.rs"] }, task_id: "t-1", created: true } },
    { branch: "ai/bob/x", pr_number: null, employee_id: EMP_BOB, worktree_id: null, outcome: { outcome: "failed", error: "fetch failed" } },
  ],
};

const never = <T,>(): Promise<T> => new Promise<T>(() => {});

/** An adapter whose calls never settle, for rendering tests. */
export const pendingApi: RepositoriesApi = {
  listRepositories: never,
  remoteBranches: never,
  previewWorkBranch: never,
  setSettings: never,
  confirmRetarget: never,
  agentBranches: never,
  staleBranches: never,
  requestCleanup: never,
  assignRepository: never,
  forgetRepository: never,
  listCompanies: never,
  previewSync: never,
  syncNow: never,
  syncHistory: never,
  ciStatuses: never,
  ciWatchSettings: never,
  setCiWatchSettings: never,
  projectSetup: never,
  detectProject: never,
  saveCheckPlan: never,
  resetCheckPlan: never,
  saveBuildSettings: never,
  listAccounts: never,
  finishChoices: never,
  setFinishChoice: never,
  pullRequests: never,
  taskPullRequests: never,
  openPullRequest: never,
  connectRepository: never,
  listEmployees: never,
};
