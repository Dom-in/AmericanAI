/**
 * Connecting GitHub (src-tauri commands/git.rs; aai-app repos/github_account.rs;
 * aai-git service/access.rs). The token goes in once, through `connect`, and no
 * answer contains it.
 */
import { call } from "./api";
import type { AppConnectionView } from "./api-apps";
import type { GitAccount } from "@/features/repositories/types";

export type { GitAccount };
export type TokenRight = "contents" | "pull_requests" | "actions" | "issues" | "statuses";
export type RightState = "granted" | "missing" | "unknown";

/** `aai_git::service::AccountAccess` */
export interface AccountAccess {
  token_kind: "fine_grained" | "classic" | null;
  repositories: { full_name: string; private: boolean }[];
  /** GitHub has further repositories that are not in the list. */
  more: boolean;
  /** The repository the rights were tried on. */
  tried_on: string | null;
  rights: { right: TokenRight; state: RightState }[];
  /** When GitHub was asked. */
  checked_at: string;
}

export type Refusal = "not_a_token" | "rejected" | "other_login" | "rate_limited" | "offline";
export type GithubConnection = { status: "connected"; account: GitAccount; access: AccountAccess | null } | { status: "refused"; reason: Refusal };

/** `aai_app::extensions::apps::GithubUse`: what stops when an account is disconnected. */
export interface GithubUse {
  repositories: { full_name: string; folder: string | null }[];
  automations: string[];
  channels: string[];
  employee_tools: boolean;
}

/** A page id, never an address: the addresses are fixed in Rust. */
export type GithubPage = "new_token" | "tokens" | "classic_tokens";

export const gitAccountsKey = ["git-accounts"] as const;

export const githubApi = {
  accounts: () => call<GitAccount[]>("git_accounts_list"),
  connect: (token: string, replace: string | null) => call<GithubConnection>("github_connect", { token, replace }),
  /** Tries every right on GitHub, with empty write requests. Only on request. */
  access: (accountId: string) => call<AccountAccess>("github_access", { accountId }),
  /** The last result of `access`, without asking GitHub. */
  savedAccess: (accountId: string) => call<AccountAccess | null>("github_saved_access", { accountId }),
  /** "owner/name" of the repositories an account reaches now; only reads. */
  repositories: (accountId: string) => call<string[]>("github_repositories", { accountId }),
  disconnect: (accountId: string) => call<void>("github_disconnect", { accountId }),
  /** What disconnecting would stop. Changes nothing. */
  use: (accountId: string) => call<GithubUse>("github_account_use", { accountId }),
  /** Employees' GitHub tools that had a token of their own use this account from now on. */
  joinTools: (accountId: string) => call<AppConnectionView>("github_tools_use_account", { accountId }),
  openPage: (page: GithubPage) => call<void>("github_open_page", { page }),
};
