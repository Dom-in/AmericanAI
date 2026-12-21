/** Pure rules of the cut-off note. */
import type { CutOff } from "@/lib/api";

/** The cut-off recorded for `step`, if its answer stopped at its output limit. */
export function cutOffAt(cutOffs: CutOff[] | undefined, step: number): CutOff | undefined {
  return cutOffs?.find((c) => c.step === step);
}
