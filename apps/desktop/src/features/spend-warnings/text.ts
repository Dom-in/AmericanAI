/**
 * Words for a spend warning (aai-budget `SpendWarning`). Only known costs are counted: when some
 * use has no known price the share is a lower bound and the text says "at least". No JSX.
 */
import type { SpendWarning } from "@/lib/api-budget";
import { formatUnits } from "@/lib/budget";
import { t } from "@/lib/i18n";

export interface SpendWarningText {
  /** "Whole company: 72% of the monthly limit is spent". */
  headline: string;
  /** "$72.00 of $100.00". */
  amounts: string;
  /** Said only when some use has no known price. */
  unknown: string | null;
}

/** `who` is the employee's name or "Whole company", as the budget page names a limit. */
export function spendWarningText(w: SpendWarning, who: string): SpendWarningText {
  const period = t(`spendWarning.period.${w.cap.period}`);
  const partly = w.unpriced_requests > 0;
  return {
    headline: t(partly ? "spendWarning.reachedAtLeast" : "spendWarning.reached", { who, pct: w.known_pct, period }),
    amounts: t("spendWarning.amounts", { spent: formatUnits("money", w.spent_micros), cap: formatUnits("money", w.cap_micros) }),
    unknown: partly ? t("spendWarning.someUnknown") : null,
  };
}

/** A stable key for one warning: cap, period and threshold. */
export const spendWarningKey = (w: SpendWarning): string => `${w.cap.id}:${w.span.start}:${w.threshold}`;
