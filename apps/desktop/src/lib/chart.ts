/** Pure chart maths for the usage chart. */
import type { UsagePoint, UsageSummary } from "./api";

export const EMPTY_SUMMARY: UsageSummary = { requests: 0, failures: 0, input_tokens: 0, output_tokens: 0, known_cost_usd: 0, requests_with_unknown_cost: 0 };

/**
 * Round a maximum up to a readable axis top: 1, 2, 2.5 or 5 times a power of ten.
 * With `integer`, the top is four whole-number steps, so a count axis never
 * shows a tick like "1.5".
 */
export function niceMax(max: number, integer = false): number {
  if (integer) return 4 * niceMax(Math.max(1, Math.ceil(max / 4)));
  if (!(max > 0)) return 1;
  const power = 10 ** Math.floor(Math.log10(max));
  const scaled = max / power;
  const step = scaled <= 1 ? 1 : scaled <= 2 ? 2 : scaled <= 2.5 ? 2.5 : scaled <= 5 ? 5 : 10;
  return step * power;
}

/** Evenly spaced axis ticks from 0 to `top`, inclusive. */
export function axisTicks(top: number, count = 4): number[] {
  return Array.from({ length: count + 1 }, (_, i) => (top * i) / count);
}

/**
 * Align backend points to the full list of bucket labels. The backend omits
 * buckets without requests; those become explicit zeros, which is a true
 * statement (no rows were recorded), not an estimate.
 */
export function fillBuckets(labels: readonly string[], points: readonly UsagePoint[]): UsagePoint[] {
  const byBucket = new Map(points.map((p) => [p.bucket, p]));
  return labels.map((bucket) => byBucket.get(bucket) ?? { bucket, summary: EMPTY_SUMMARY });
}

/** Indices of the buckets that get an x-axis label, so labels never collide. */
export function labelIndices(count: number, maxLabels: number): number[] {
  if (count <= 0) return [];
  if (count <= maxLabels) return Array.from({ length: count }, (_, i) => i);
  const step = Math.ceil(count / maxLabels);
  const out: number[] = [];
  for (let i = count - 1; i >= 0; i -= step) out.unshift(i);
  return out;
}
