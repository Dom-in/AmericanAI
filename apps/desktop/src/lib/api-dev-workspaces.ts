/**
 * Development workspaces: each task's own copy of a repository
 * (aai-app dev_workspaces.rs). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type RunId, type TaskId } from "./api";
import type { PinnedFile, RepoActionKind } from "./api-repo-actions";

/** `RunningAction`: an approved action running in the workspace now. */
export interface WorkspaceRunning {
  run_id: string;
  name: string;
  kind: RepoActionKind;
}

/** `WorkspacePullRequest`. `draft_prepared`: described, but not opened on the host yet. */
export interface WorkspacePullRequest {
  number: number | null;
  url: string | null;
  state: "draft_prepared" | "open" | "merged" | "closed";
}

/** `DevWorkspace`. */
export interface DevWorkspace {
  id: string;
  /** `null`: the repository was removed from the app; the folder is still here. */
  repository_id: string | null;
  repository: string;
  project: string | null;
  employee_id: EmployeeId | null;
  employee_name: string | null;
  task_id: TaskId | null;
  task_title: string | null;
  branch: string;
  folder: string;
  /** The folder was deleted outside the app. */
  missing: boolean;
  /** Files that differ from where the task started; `null` when they could not be read (`problem`). */
  changed_files: number | null;
  problem: string | null;
  /** An employee is working here right now. */
  working: boolean;
  /** Known once the run has started. */
  working_run: RunId | null;
  running: WorkspaceRunning[];
  approvals_waiting: number;
  pull_request: WorkspacePullRequest | null;
  can_run_actions: boolean;
  created_at: IsoDateTime;
}

export type WorkspaceChange = "added" | "modified" | "deleted" | "renamed" | "conflict";

/** `WorkspaceFile`. */
export interface WorkspaceFile {
  path: string;
  old_path: string | null;
  change: WorkspaceChange;
  /** All of the change is in a commit on the branch. */
  committed: boolean;
}

/** `DevWorkspaceDetail`. */
export interface DevWorkspaceDetail {
  workspace: DevWorkspace;
  files: WorkspaceFile[];
  /** Files git was told not to report changes in; they may differ unseen. */
  unreported: string[];
}

/** `WorkspaceDiff`. */
export type WorkspaceDiff =
  | { state: "patch"; text: string; truncated: boolean }
  | { state: "new_file"; text: string; truncated: boolean }
  | { state: "not_text" }
  | { state: "sensitive" }
  | { state: "unchanged" }
  | { state: "unreadable"; reason: string };

/** `UnsavedItem`: in no commit, so cleaning up deletes it for good. */
export interface UnsavedItem extends PinnedFile {
  /** Git ignores it: build output, installed packages, local settings. */
  ignored: boolean;
}

/** `CleanupPreview`. */
export interface CleanupPreview {
  branch: string;
  unsaved: UnsavedItem[];
  /** Why it cannot be cleaned up now. */
  blocked: string | null;
}

export const devWorkspacesApi = {
  list: (companyId: CompanyId) => call<DevWorkspace[]>("dev_workspaces", { companyId }),
  get: (companyId: CompanyId, workspaceId: string) => call<DevWorkspaceDetail>("dev_workspace", { companyId, workspaceId }),
  diff: (companyId: CompanyId, workspaceId: string, path: string) => call<WorkspaceDiff>("dev_workspace_diff", { companyId, workspaceId, path }),
  openFolder: (companyId: CompanyId, workspaceId: string) => call<void>("dev_workspace_open_folder", { companyId, workspaceId }),
  cleanupPreview: (companyId: CompanyId, workspaceId: string) => call<CleanupPreview>("dev_workspace_cleanup_preview", { companyId, workspaceId }),
  /** `confirmedFiles`: the unsaved files exactly as shown; refused if the folder holds anything else by now. */
  cleanUp: (companyId: CompanyId, workspaceId: string, confirmedFiles: readonly PinnedFile[]) => call<void>("dev_workspace_clean_up", { companyId, workspaceId, confirmedFiles }),
} as const;
