import type { FallbackChain } from "@/features/fallback-blocks/types";
import type { EmployeeProfileView } from "@/lib/api";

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
