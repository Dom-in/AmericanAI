/**
 * Tasks from pull request review comments (aai-ciwatch comments/; aai-app
 * repos.rs). Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

/** `CommentSettings`. */
export interface PrCommentSettings {
  enabled: boolean;
  max_fix_tasks: number;
  /** GitHub logins whose review comments become tasks. */
  reviewers: string[];
}

/** `PrCommentStatus`: one open pull request. */
export interface PrCommentStatus {
  repository_id: string;
  pr_number: number;
  employee_id: string;
  last_task: string | null;
  fix_tasks: number;
  /** Comments no task was made for, because the limit was reached. */
  left_to_owner: number;
  owner_notified_at: IsoDateTime | null;
  last_checked_at: IsoDateTime | null;
  next_check_at: IsoDateTime | null;
  last_error: string | null;
}

export const prCommentsApi = {
  settings: (repositoryId: string) => call<PrCommentSettings>("pr_comments_settings_get", { repositoryId }),
  /** Owner only; audited. Returns the settings as saved. */
  save: (repositoryId: string, settings: PrCommentSettings) => call<PrCommentSettings>("pr_comments_settings_set", { repositoryId, settings }),
  status: (repositoryId: string) => call<PrCommentStatus[]>("pr_comments_status", { repositoryId }),
} as const;
