/**
 * Setup-check presentation. No JSX; unit tested in `checkup.test.ts`.
 */
import type { CheckupReport, Finding, Severity } from "./api-checkup";
import type { WorkTone as Tone } from "./work";

export const SEVERITY_TONE: Record<Severity, Tone> = { info: "neutral", warn: "warn", high: "danger" };
const RANK: Record<Severity, number> = { high: 0, warn: 1, info: 2 };

/** Most severe first, then by id (the backend sends them so; kept stable here). */
export function sortFindings(findings: readonly Finding[]): Finding[] {
  return [...findings].sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.id.localeCompare(b.id));
}

export function countBySeverity(findings: readonly Finding[]): Record<Severity, number> {
  const out: Record<Severity, number> = { high: 0, warn: 0, info: 0 };
  for (const f of findings) out[f.severity] += 1;
  return out;
}

/** Every group ran and nothing was found. A group that could not run is never "all clear". */
export function allClear(report: CheckupReport): boolean {
  return report.findings.length === 0 && report.checks.every((c) => c.status.status === "ran");
}

/** A fix that only opens a screen, as an in-app route (`/...`); anything else is not a route. */
export function fixRoute(finding: Finding): string | null {
  const fix = finding.fix;
  if (!fix || fix.action !== "open_screen") return null;
  const route = fix.route;
  return typeof route === "string" && route.startsWith("/") && !route.startsWith("//") ? route : null;
}
