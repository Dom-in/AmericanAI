/**
 * Repository actions: the owner's approved setup script and commands
 * (aai-projectkit actions, aai-app repo_actions.rs). Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime, type TaskId } from "./api";

export type RepoActionKind = "setup" | "test" | "build" | "server" | "other";

/** `ActionDraft`. */
export interface RepoActionDraft {
  kind: RepoActionKind;
  name: string;
  command: string;
  working_directory: string | null;
  /** Always `null` for a server. */
  timeout_secs: number | null;
}

/** `PinnedFile`. */
export interface PinnedFile {
  path: string;
  sha256: string;
}

/** `RepoActionCheck`: what an approval would cover. */
export interface RepoActionCheck {
  draft: RepoActionDraft;
  pinned_files: PinnedFile[];
  sha256: string;
  refused: string | null;
  unusual: boolean;
}

/** `RepoAction`. */
export interface RepoAction extends RepoActionDraft {
  id: string;
  repository_id: string;
  pinned_files: PinnedFile[];
  sha256: string;
  approved_by: string;
  approved_at: IsoDateTime;
}

/** `RepoActionView`. */
export interface RepoActionView extends RepoAction {
  needs_approval: string | null;
}

export type RepoActionRunStatus = "running" | "passed" | "failed" | "timed_out" | "stopped" | "not_started" | "interrupted";

/** `ActionRun`. */
export interface RepoActionRun {
  id: string;
  action_id: string | null;
  repository_id: string;
  task_id: TaskId | null;
  kind: RepoActionKind;
  name: string;
  command: string;
  sha256: string;
  folder: string;
  status: RepoActionRunStatus;
  exit_code: number | null;
  /** Empty in lists; read one run for its output. */
  output: string;
  output_cut: boolean;
  error: string | null;
  head_commit: string | null;
  uncommitted: boolean;
  started_by: string;
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
  proof_criterion: number | null;
}

/** `RepoWorkFolder`. */
export interface RepoWorkFolder {
  task_id: TaskId;
  task_title: string;
  branch: string;
  criteria: string[];
}

/** `ChangedFile`: one difference in a task's folder from where it started. A folder git ignores ends in `/`. */
export interface RepoFolderChange {
  path: string;
  /** Of what is there now; `deleted` when it is gone. */
  sha256: string;
  /** Decides what commands run (package.json, build.rs, an ignored folder...). */
  decides_what_runs: boolean;
}

/** `aai_git::StartPoint`: where new work folders start, as the app last read it. */
export interface RepoStartPoint {
  branch: string;
  commit: string;
  /** Fetched by the app from the remote, not read from the local branch. */
  fetched: boolean;
  recorded_at: string;
}

/** `RepoActionsView`. */
export interface RepoActionsView {
  repository_id: string;
  actions: RepoActionView[];
  runs: RepoActionRun[];
  work_folders: RepoWorkFolder[];
  suggestions: RepoActionDraft[];
  has_clone: boolean;
  max_actions: number;
  /** `null` until the first work folder is made. */
  start_point: RepoStartPoint | null;
  /** The local branch no longer matches: new work folders are refused until it is read again. */
  branch_moved: boolean;
  /** First line of the start point's commit message. */
  start_point_subject: string | null;
  /** Has a host account: start points are read from the host. Without one, the first came from this computer. */
  has_host: boolean;
}

export const repoActionsApi = {
  /** `taskId`: only that task's folder and runs. */
  list: (repositoryId: string, taskId?: TaskId) => call<RepoActionsView>("repo_actions", { repositoryId, taskId: taskId ?? null }),
  check: (repositoryId: string, draft: RepoActionDraft) => call<RepoActionCheck>("repo_action_check", { repositoryId, draft }),
  approve: (repositoryId: string, draft: RepoActionDraft, sha256: string, replaces: string | null) => call<RepoAction>("repo_action_approve", { repositoryId, draft, sha256, replaces }),
  remove: (actionId: string) => call<void>("repo_action_remove", { actionId }),
  folderChanges: (repositoryId: string, taskId: TaskId) => call<RepoFolderChange[]>("repo_action_folder_changes", { repositoryId, taskId }),
  /** `confirmedFiles`: the changes of the task's folder exactly as shown; the run is refused if the folder differs. */
  run: (actionId: string, sha256: string, taskId: TaskId | null, confirmedFiles: readonly PinnedFile[]) => call<RepoActionRun>("repo_action_run", { actionId, sha256, taskId, confirmedFiles }),
  getRun: (runId: string) => call<RepoActionRun>("repo_action_run_get", { runId }),
  stop: (runId: string) => call<void>("repo_action_run_stop", { runId }),
  /** Owner or admin: read again where new work folders start (fetched from the remote when there is one). */
  refreshStartPoint: (repositoryId: string) => call<RepoStartPoint>("repo_action_start_point_refresh", { repositoryId }),
  useAsProof: (runId: string, criterion: number) => call<RepoActionRun>("repo_action_use_as_proof", { runId, criterion }),
} as const;
