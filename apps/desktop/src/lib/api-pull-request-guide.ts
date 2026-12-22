/** From "connect GitHub" to the first pull request (src-tauri commands/git.rs `pull_request_guide`; aai-app repos/guide.rs). */
import { call } from "./api";
import type { TokenRight } from "./api-github-account";
import type { FinishChoice, GitAccount, PreparedPullRequest } from "@/features/repositories/types";

export type GuideStepId = "git" | "github" | "repository" | "company" | "employee" | "finish" | "task" | "pull_request";

export type GuideProblem =
  | "git_missing"
  | "not_connected"
  | "not_checked"
  | "token_refused"
  | "nothing_reachable"
  | "rights_missing"
  | "no_repository"
  | "not_downloaded"
  | "folder_gone"
  | "no_company"
  | "no_company_chosen"
  | "nobody_hired"
  | "nobody_ready"
  | "closed_to_employees"
  | "no_new_branches"
  | "not_chosen"
  | "no_task"
  | "task_not_started"
  | "task_held"
  | "task_failed"
  | "task_without_changes"
  | "ready_to_open"
  | "refused";

export interface GuideStep {
  id: GuideStepId;
  done: boolean;
  /** Null on an open step: an earlier one comes first, or it is being worked on. */
  problem: GuideProblem | null;
}

export type GuideBlocker = "paused" | "no_ai" | "no_code_tools" | "app_not_allowed" | "files_not_allowed" | "app_missing" | "app_signed_out" | "app_off" | "repository_not_trusted";

export interface GuideEmployee {
  id: string;
  name: string;
  title: string;
  /** The agent app they work through, by name. */
  app: string | null;
  /** Null: ready. */
  blocker: GuideBlocker | null;
}

export interface GuideRepository {
  id: string;
  /** `owner/name`. */
  name: string;
  company_id: string | null;
  project_id: string | null;
  work_branch: string;
  local_path: string | null;
  /** It has a pull request already. */
  opened: boolean;
}

export interface GuideTask {
  id: string;
  title: string;
  company_id: string;
  assignee: string | null;
  run_id: string | null;
  working: boolean;
  error: string | null;
}

export interface GuidePullRequest {
  number: number;
  url: string | null;
  title: string | null;
  state: "open" | "merged" | "closed";
}

export interface PullRequestGuide {
  steps: GuideStep[];
  /** The first step that is not done; null at the end. */
  current: GuideStepId | null;
  stopped: boolean;
  account: GitAccount | null;
  missing_rights: TokenRight[];
  /** Some rights could not be checked. */
  rights_unsure: boolean;
  repositories: GuideRepository[];
  repository: string | null;
  employees: GuideEmployee[];
  finish: FinishChoice | null;
  task: GuideTask | null;
  /** Waiting for a click, or refused. */
  prepared: PreparedPullRequest | null;
  pull_request: GuidePullRequest | null;
}

/** `another`: one that is not connected yet. */
export type GuideFor = { repository: string } | "latest" | "another";

export const pullRequestGuideApi = {
  get: (about: GuideFor) => call<PullRequestGuide>("pull_request_guide", { repositoryId: typeof about === "object" ? about.repository : null, another: about === "another" }),
};
