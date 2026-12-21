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
  /** Files that decide what runs and differ from the repository's own folder; confirmed before a run here. */
  changed_project_files: string[];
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
}

export const repoActionsApi = {
  list: (repositoryId: string) => call<RepoActionsView>("repo_actions", { repositoryId }),
  check: (repositoryId: string, draft: RepoActionDraft) => call<RepoActionCheck>("repo_action_check", { repositoryId, draft }),
  approve: (repositoryId: string, draft: RepoActionDraft, sha256: string, replaces: string | null) => call<RepoAction>("repo_action_approve", { repositoryId, draft, sha256, replaces }),
  remove: (actionId: string) => call<void>("repo_action_remove", { actionId }),
  run: (actionId: string, sha256: string, taskId: TaskId | null, confirmedFiles: readonly string[]) => call<RepoActionRun>("repo_action_run", { actionId, sha256, taskId, confirmedFiles }),
  getRun: (runId: string) => call<RepoActionRun>("repo_action_run_get", { runId }),
  stop: (runId: string) => call<void>("repo_action_run_stop", { runId }),
  useAsProof: (runId: string, criterion: number) => call<RepoActionRun>("repo_action_use_as_proof", { runId, criterion }),
} as const;
