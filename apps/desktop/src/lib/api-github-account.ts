/**
 * Connecting GitHub (src-tauri commands/git.rs; aai-app repos/github_account.rs;
 * aai-git service/access.rs). The token goes in once, through `connect`, and no
 * answer contains it.
 */
import { call } from "./api";
import type { GitAccount } from "@/features/repositories/types";

export type { GitAccount };
export type TokenRight = "contents" | "pull_requests" | "actions" | "issues";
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
}

export type Refusal = "not_a_token" | "rejected" | "other_login" | "rate_limited" | "offline";
export type GithubConnection = { status: "connected"; account: GitAccount; access: AccountAccess | null } | { status: "refused"; reason: Refusal };

/** A page id, never an address: the addresses are fixed in Rust. */
export type GithubPage = "new_token" | "tokens" | "classic_tokens";

export const gitAccountsKey = ["git-accounts"] as const;

export const githubApi = {
  accounts: () => call<GitAccount[]>("git_accounts_list"),
  connect: (token: string, replace: string | null) => call<GithubConnection>("github_connect", { token, replace }),
  access: (accountId: string) => call<AccountAccess>("github_access", { accountId }),
  disconnect: (accountId: string) => call<void>("github_disconnect", { accountId }),
  openPage: (page: GithubPage) => call<void>("github_open_page", { page }),
};
