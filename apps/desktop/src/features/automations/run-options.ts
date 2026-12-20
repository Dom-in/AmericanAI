/**
 * "When it runs" of one automation (aai-automation service/options.rs). Pure: the choices the
 * dialog offers. The backend checks every value again and refuses circles.
 */
import type { AutomationView, RunOptions } from "@/lib/api-automations";

export const RETRY_CHOICES = [0, 1, 2, 3, 4, 5] as const;
/** Seconds before the first retry. */
export const WAIT_CHOICES = [10, 60, 300, 900, 3600] as const;

/** The offered values plus the saved one, when a definition holds something else. */
export function choices(offered: readonly number[], current: number): number[] {
  return [...new Set([...offered, current])].sort((a, b) => a - b);
}

/** A wait in the largest unit that keeps it whole. */
export function waitUnit(seconds: number): { unit: "waitSeconds" | "waitMinutes"; count: number } {
  return seconds >= 60 && seconds % 60 === 0 ? { unit: "waitMinutes", count: seconds / 60 } : { unit: "waitSeconds", count: seconds };
}

/** Automations this one may run after: the others of the same company. */
export function possibleSources(view: AutomationView, all: readonly AutomationView[]): AutomationView[] {
  return all.filter((a) => a.workflow.id !== view.workflow.id && a.workflow.company === view.workflow.company);
}

/** Missed times only matter while the automation keeps its own schedule. */
export function asksAboutMissed(o: RunOptions): boolean {
  return o.missed !== null && o.run_after === null;
}

export function changed(a: RunOptions, b: RunOptions): boolean {
  return a.missed !== b.missed || a.retries !== b.retries || a.first_wait_secs !== b.first_wait_secs || a.run_after !== b.run_after;
}
