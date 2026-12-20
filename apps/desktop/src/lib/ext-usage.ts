/**
 * Subscription headroom as the vendor's CLI itself reported it during a run
 * (`aai_app::ext_agents::ObservedUsage`). Only what the CLI sent is shown:
 * without a report the answer is "not available", never an estimate.
 */
import type { IsoDateTime } from "./api";
import { formatRelative, formatUntil } from "./format";
import { t } from "./i18n";

/** `aai_extagent::UsageWindow`. */
export interface UsageWindow {
  /** The vendor's own name for the window (`five_hour`, `seven_day`, ...). */
  window: string;
  used_percent: number | null;
  resets_at: IsoDateTime | null;
  limited: boolean;
}

export interface ObservedUsage {
  observed_at: IsoDateTime;
  windows: UsageWindow[];
}

/** One line per reported window, e.g. "five_hour: 42% used, resets in 3 h". */
export function usageLines(usage: ObservedUsage | null | undefined, now: Date = new Date()): string[] {
  if (!usage || usage.windows.length === 0) return [];
  return usage.windows.map((w) => {
    const state = w.limited
      ? t("externalAgents.usageLimited")
      : w.used_percent != null
        ? t("externalAgents.usageUsed", { percent: Math.round(w.used_percent) })
        : t("externalAgents.usageNoPercent");
    const reset = w.resets_at ? t("externalAgents.usageResets", { when: formatUntil(w.resets_at, now) }) : "";
    return `${w.window}: ${state}${reset ? `, ${reset}` : ""}`;
  });
}

/** When the CLI last reported, for a "reported 2 h ago" note. */
export function usageSeen(usage: ObservedUsage | null | undefined, now: Date = new Date()): string | null {
  return usage && usage.windows.length > 0 ? t("externalAgents.usageSeen", { when: formatRelative(usage.observed_at, now) }) : null;
}
