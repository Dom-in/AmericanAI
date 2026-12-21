import type { FallbackChain } from "@/features/fallback-blocks/types";
import type { EmployeeProfileView } from "@/lib/api";
import type { ChatGptPlanAccount } from "@/lib/api-chatgpt";

/**
 * The account an employee answers with: the one at work now, else the first
 * of their saved order, else the one their latest run used. A saved order that
 * names only a service leaves the account open, so it says nothing.
 */
export function planAccountOf(chain: Pick<FallbackChain, "steps"> | null, profile: Pick<EmployeeProfileView, "current_run" | "recent_runs"> | undefined): string | null {
  const now = profile?.current_run?.current_model;
  if (now) return now.account_id;
  const first = chain?.steps.find((s) => s.type === "try");
  if (first) return first.target.kind === "provider" ? null : first.target.account_id;
  return profile?.recent_runs[0]?.current_model?.account_id ?? null;
}

/** OpenAI lets AmericanAI use this account, as far as it has told us. */
export const isUsable = (a: ChatGptPlanAccount) => a.state === "ready" || a.state === "limit_reached" || a.state === "problem";

/**
 * The plan in use is at its limit, so no other ChatGPT account is offered: apps "must
 * not enable or encourage [...] creating multiple accounts, splitting usage,
 * rotating accounts, or otherwise bypassing usage limits"
 * (openai.com/policies/sign-in-with-chatgpt-terms, 3.1, read 2026-12-21).
 * An account that is not in use keeps its last state, so it only counts when
 * none is in use: switching the limited one off is no way round this either.
 */
export const atLimit = (accounts: readonly ChatGptPlanAccount[]) => {
  const inUse = accounts.filter((a) => a.active);
  return (inUse.length ? inUse : accounts).some((a) => a.state === "limit_reached");
};

/** Another account may not be taken into use now; the limited one itself may. */
export const isLocked = (a: ChatGptPlanAccount, accounts: readonly ChatGptPlanAccount[]) => a.state !== "limit_reached" && !a.active && atLimit(accounts);
