/** Forgejo accounts, without React: what the screens show and check before anything is sent. */
import type { GitAccount } from "@/lib/api-github-account";

/** The built-in Forgejo entry in the Marketplace (`aai_app::extensions::apps::FORGEJO_APP`). */
export const FORGEJO_APP = "forgejo";

export function forgejoAccounts(accounts: readonly GitAccount[]): GitAccount[] {
  return accounts.filter((a) => a.provider === "forgejo");
}

/** The server's address from the account's API address (`https://codeberg.org/api/v1` → `https://codeberg.org`). */
export function serverOf(baseUrl: string | null): string | null {
  if (!baseUrl) return null;
  return baseUrl.replace(/\/+$/, "").replace(/\/api\/v1$/, "");
}

/** The server's name to show next to an account (`codeberg.org`). */
export function serverName(baseUrl: string | null): string {
  const server = serverOf(baseUrl);
  if (!server) return "";
  return server.replace(/^[a-z]+:\/\//i, "");
}

/**
 * Whether an address can be sent at all: https, or http only for this computer, like the
 * backend's check (aai-git `forgejo_api_base`), which has the last word.
 */
export function addressProblem(address: string): "empty" | "not_secure" | null {
  const a = address.trim();
  if (!a) return "empty";
  const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(a)?.[1]?.toLowerCase();
  if (!scheme || scheme === "https") return null;
  if (scheme === "http" && /^http:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(a)) return null;
  return "not_secure";
}

/**
 * What GitHub has here and Forgejo does not get in this version, each shown switched off
 * with its reason: they read GitHub's own APIs (aai-ciwatch), or GitHub's hosted tools.
 */
export const NOT_FOR_FORGEJO = ["events", "testFixes", "channels", "tools"] as const;
export type NotForForgejo = (typeof NOT_FOR_FORGEJO)[number];
