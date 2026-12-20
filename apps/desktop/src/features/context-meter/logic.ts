import type { ContextMeasure } from "@/lib/api-context-meter";

/** The parts that hold something, largest first. */
export function shownShares(m: ContextMeasure): ContextMeasure["shares"] {
  return m.shares.filter((s) => s.tokens > 0).sort((a, b) => b.tokens - a.tokens);
}

/** A part's bar as a share of everything held. */
export function barWidth(tokens: number, total: number): string {
  return total > 0 ? `${Math.min(100, (tokens / total) * 100).toFixed(1)}%` : "0%";
}
