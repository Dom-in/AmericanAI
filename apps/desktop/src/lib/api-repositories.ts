/**
 * The Repositories screen's adapter (features/repositories/types.ts
 * `RepositoriesApi`) over the Tauri commands in src-tauri commands/
 * repo_sync.rs, ci_watch.rs, git.rs and project_setup.rs. Arguments are
 * camelCase at the top level; the acting person is never sent: owner
 * commands take the signed-in session.
 */
import { api, call } from "./api";
import { projectsApi } from "./api-projects";
import { t } from "./i18n";
import { toast } from "./toast";
import type {
  CheckPlan,
  CiWatchSettings,
  CleanupRequest,
  CompanyRef,
  ConnectRepositoryInput,
  ConnectedRepo,
  EmployeeRef,
  FinishChoice,
  GitAccount,
  OpenAgentBranch,
  PlanRecord,
  PrCiStatus,
  PreparedPullRequest,
  ProjectSetupView,
  RepoApproval,
  RepoApprovalOutcome,
  RepoSyncView,
  RepositoriesApi,
  RepositoryAssignment,
  RepositoryForgotten,
  RetargetConfirmation,
  SettingsChange,
  SettingsPatch,
  StaleBranch,
  SyncPlan,
  SyncRun,
  WorkBranchPreview,
  BuildSettings,
} from "@/features/repositories/types";

/** What `git_connect_repository` returns: the repository and what was set up for it. */
export interface ConnectedRepository {
  repository: ConnectedRepo;
  checked_out: string;
  template_defaults_applied: boolean;
  template_defaults_error: string | null;
  /** Why the answer about finished work was not saved; pull requests are then only prepared. */
  open_pull_requests_error: string | null;
}

/** Every employee of every company, as `{ id, name }` for the screen's pickers and labels. */
async function listEmployees(): Promise<EmployeeRef[]> {
  const companies = await api.companiesList();
  const views = await Promise.all(companies.map((c) => api.orgView(c.id, false)));
  return views.flatMap((v) => v.employees.map((row) => ({ id: row.employee.id, name: row.employee.name })));
}

/** The companies to choose from, with the projects of each. */
async function listCompanies(): Promise<CompanyRef[]> {
  const companies = await api.companiesList();
  return Promise.all(
    companies.map(async (c) => ({ id: c.id, name: c.name, projects: (await projectsApi.projectsList(c.id)).map((r) => ({ id: r.project.id, name: r.project.name })) })),
  );
}

export const repositoriesApi: RepositoriesApi & { pickFolder: () => Promise<string | null> } = {
  listRepositories: () => call<RepoSyncView[]>("repo_sync_list"),
  remoteBranches: (repositoryId) => call<string[]>("repo_sync_remote_branches", { repositoryId }),
  previewWorkBranch: (repositoryId, to) => call<WorkBranchPreview>("repo_sync_work_branch_preview", { repositoryId, to }),
  setSettings: (repositoryId, patch: SettingsPatch) => call<SettingsChange>("repo_sync_settings_set", { repositoryId, patch }),
  confirmRetarget: (repositoryId, branches) => call<RetargetConfirmation>("repo_sync_confirm_retarget", { repositoryId, branches }),
  agentBranches: (repositoryId) => call<OpenAgentBranch[]>("repo_sync_agent_branches", { repositoryId }),
  staleBranches: (repositoryId) => call<StaleBranch[]>("repo_sync_stale_branches", { repositoryId }),
  requestCleanup: (repositoryId, branches) => call<CleanupRequest>("repo_sync_request_cleanup", { repositoryId, branches }),
  approvals: (repositoryId, limit) => call<RepoApproval[]>("repo_sync_approvals", { repositoryId, limit }),
  decideApproval: (approvalId, approve) => call<RepoApprovalOutcome>("repo_sync_approval_decide", { approvalId, approve }),
  previewSync: (repositoryId) => call<SyncPlan>("repo_sync_preview", { repositoryId }),
  syncNow: (repositoryId) => call<SyncRun>("repo_sync_now", { repositoryId }),
  syncHistory: (repositoryId, limit) => call<SyncRun[]>("repo_sync_history", { repositoryId, limit }),
  ciStatuses: (repositoryId) => call<PrCiStatus[]>("ci_watch_status", { repositoryId }),
  ciWatchSettings: (repositoryId) => call<CiWatchSettings>("ci_watch_settings_get", { repositoryId }),
  setCiWatchSettings: async (repositoryId, settings) => {
    await call<CiWatchSettings>("ci_watch_settings_set", { repositoryId, settings });
  },
  projectSetup: (repositoryId) => call<ProjectSetupView>("project_setup_get", { repositoryId }),
  detectProject: (repositoryId) => call<ProjectSetupView>("project_setup_detect", { repositoryId }),
  saveCheckPlan: (repositoryId, plan: CheckPlan, revision) => call<PlanRecord>("project_plan_save", { repositoryId, plan, revision }),
  resetCheckPlan: (repositoryId) => call<PlanRecord>("project_plan_reset", { repositoryId }),
  saveBuildSettings: (repositoryId, build: BuildSettings) => call<BuildSettings>("project_build_settings_set", { repositoryId, settings: build }),
  listAccounts: () => call<GitAccount[]>("git_accounts_list"),
  connectRepository: async (input: ConnectRepositoryInput) => {
    const done = await call<ConnectedRepository>("git_connect_repository", { input });
    if (done.open_pull_requests_error) toast("error", t("pullRequests.choice.notSavedOnConnect"), done.open_pull_requests_error);
    return done.repository;
  },
  finishChoices: () => call<FinishChoice[]>("repo_finish_choices"),
  setFinishChoice: (repositoryId, opensItself) => call<FinishChoice>("repo_finish_choice_set", { repositoryId, opensItself }),
  pullRequests: (repositoryId) => call<PreparedPullRequest[]>("repo_pull_requests", { repositoryId }),
  taskPullRequests: (taskId) => call<PreparedPullRequest[]>("task_pull_requests", { taskId }),
  openPullRequest: (proposalId, commit) => call<PreparedPullRequest>("pull_request_open", { proposalId, commit }),
  assignRepository: (repositoryId, companyId, projectId) => call<RepositoryAssignment>("git_repository_assign", { repositoryId, companyId, projectId }),
  forgetRepository: (repositoryId) => call<RepositoryForgotten>("git_repository_forget", { repositoryId }),
  /** The system's folder dialog; null when it was closed. */
  pickFolder: () => call<string | null>("git_repository_pick_folder"),
  listCompanies,
  listEmployees,
};
