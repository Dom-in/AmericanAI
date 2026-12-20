/** Presentation of saved skill tests. Pure, so it is unit tested. */
import type { SkillTestRunView } from "@/lib/api-skill-tests";

/** One expected text per line. */
export function expectsFrom(text: string): string[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "");
}

export type RunOutcome = "gone" | "working" | "noAnswer" | "answered";

/** Where a try stands. "noAnswer": its task ended without one. */
export function runOutcome(r: SkillTestRunView): RunOutcome {
  if (r.answer !== null) return "answered";
  if (r.task_status === null) return "gone";
  return r.task_status === "failed" || r.task_status === "cancelled" || r.task_status === "completed" ? "noAnswer" : "working";
}

export function missing(r: SkillTestRunView): string[] {
  return r.checks.filter((c) => !c.found).map((c) => c.text);
}
