/**
 * Connecting Forgejo (src-tauri commands/git.rs; aai-app repos/forgejo_account.rs;
 * aai-git provider/forgejo.rs). The token goes in once, through `connect`, and no
 * answer contains it. Checking, listing repositories and disconnecting are the
 * account-wide commands GitHub uses too: they take any git account.
 */
import { call } from "./api";
import { githubApi, type AccountAccess, type GitAccount } from "./api-github-account";

/** `aai_app::repos::ForgejoRefusal`: why a token was not connected. Nothing was kept. */
export type ForgejoRefusal = "bad_address" | "not_a_token" | "not_forgejo" | "missing_scopes" | "rejected" | "other_login" | "rate_limited" | "offline";
export type ForgejoConnection = { status: "connected"; account: GitAccount; access: AccountAccess | null } | { status: "refused"; reason: ForgejoRefusal };

/** The scopes a token needs (`aai_git::provider::FORGEJO_SCOPES`), as Forgejo names them. */
export const FORGEJO_SCOPES = ["write:repository", "write:issue", "read:user"] as const;

/** Whose token page to open: of an address typed in, or of a connected account. */
export type ForgejoTokensFor = { for: "address"; address: string } | { for: "account"; account_id: string };

export const forgejoApi = {
  /** `address` is the server (e.g. codeberg.org); with `replace` it is not needed. */
  connect: (address: string | null, token: string, replace: string | null) => call<ForgejoConnection>("forgejo_connect", { address, token, replace }),
  openTokens: (of: ForgejoTokensFor) => call<void>("forgejo_open_tokens", { of }),
  access: githubApi.access,
  savedAccess: githubApi.savedAccess,
  repositories: githubApi.repositories,
  disconnect: githubApi.disconnect,
  use: githubApi.use,
};
