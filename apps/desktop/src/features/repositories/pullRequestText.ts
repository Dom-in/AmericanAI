/** Why a pull request was not opened, in the owner's language where the reason is one the app itself gives. */
import { t } from "@/lib/i18n";
import type { PreparedPullRequest } from "./types";

const KNOWN: readonly [RegExp, string][] = [
  [/^A check failed\.$/, "checkFailed"],
  [/emergency stop/i, "stopped"],
  [/no longer allow it to be opened by itself/, "takenBack"],
  [/the work was paused/, "paused"],
  [/was closed on the host/, "closed"],
  [/was changed on the host since/, "changed"],
];

export function problemText(pr: Pick<PreparedPullRequest, "problem">): string | null {
  if (!pr.problem) return null;
  const known = KNOWN.find(([re]) => re.test(pr.problem!));
  return known ? t(`pullRequests.problem.${known[1]}`) : t("pullRequests.problem.other", { why: pr.problem });
}

/** Why a click did not open it, for the toast. */
export function openErrorText(e: unknown): string {
  const why = e instanceof Error ? e.message : String(e);
  return why.includes("newer work than the one you looked at") ? t("pullRequests.problem.newer") : why;
}
