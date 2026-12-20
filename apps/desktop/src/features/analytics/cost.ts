/** How a recorded cost reads when some of its requests have no known price. Unit tested. */
import type { UsageSummary } from "@/lib/api";
import { formatUsd } from "@/lib/format";
import { t } from "@/lib/i18n";

export interface CostView {
  text: string;
  /** Says how many requests the figure leaves out; null when it is complete. */
  note: string | null;
}

/**
 * The known sum when it is complete, "at least $X" when some prices are missing, and "Unknown"
 * when none is known. A missing price never reads as $0.
 */
export function costView(s: Pick<UsageSummary, "known_cost_usd" | "requests_with_unknown_cost">): CostView {
  const missing = s.requests_with_unknown_cost;
  if (missing === 0) return { text: formatUsd(s.known_cost_usd), note: null };
  return {
    text: s.known_cost_usd > 0 ? t("budgets.atLeast", { amount: formatUsd(s.known_cost_usd) }) : t("budgets.unknown"),
    note: t("budgets.unknownRequests", { count: missing }),
  };
}
