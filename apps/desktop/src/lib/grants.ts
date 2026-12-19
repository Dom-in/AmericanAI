/**
 * Permission-grant presentation. No JSX; unit tested in `grants.test.ts`.
 */
import type { Grant } from "./api-grants";
import type { WorkTone as Tone } from "./work";

export type GrantState = "active" | "revoked" | "expired";

/** Not revoked and not expired at `now` (aai-security `Grant::is_active`). */
export function grantState(g: Grant, now: Date = new Date()): GrantState {
  if (g.revoked_at) return "revoked";
  return now < new Date(g.expires_at) ? "active" : "expired";
}

export const GRANT_TONE: Record<GrantState, Tone> = { active: "ok", revoked: "neutral", expired: "neutral" };

/** Active grants first (soonest to expire first), then the rest newest first. */
export function sortGrants(grants: readonly Grant[], now: Date = new Date()): Grant[] {
  const active = grants.filter((g) => grantState(g, now) === "active").sort((a, b) => a.expires_at.localeCompare(b.expires_at));
  const rest = grants.filter((g) => grantState(g, now) !== "active").sort((a, b) => b.created_at.localeCompare(a.created_at));
  return [...active, ...rest];
}

/** The backend refuses a blank reason; it is kept in the audit trail. */
export const reasonOk = (reason: string) => reason.trim().length > 0;

/** Query-key root for every grant query; invalidated after any change. */
export const GRANTS_KEY = ["grants"] as const;
