/**
 * "Check my setup" (aai-checkup finding.rs; src-tauri commands/checkup.rs).
 * Read-only checks; applying one fix runs the authorised call it names
 * (aai-app checkup.rs) and only ever makes the setup stricter.
 * Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

export type Severity = "info" | "warn" | "high";
export type FindingKind = "problem" | "could_not_check";
export interface Subject {
  kind: string;
  id: string;
  name: string | null;
}
/** `Fix`: a label with its `FixAction` flattened in (serde `tag = "action"`). */
export type Fix = { label: string; action: string } & Record<string, unknown>;
export interface Finding {
  id: string;
  kind: FindingKind;
  severity: Severity;
  title: string;
  explanation: string;
  subject: Subject | null;
  details: string[];
  fix: Fix | null;
}
/** `CheckStatus`: serde `tag = "status"`. */
export type CheckStatus = { status: "ran"; findings: number } | { status: "could_not_check"; reason: string };
export interface CheckSummary {
  group: string;
  area: string;
  status: CheckStatus;
}
export interface CheckupReport {
  generated_at: IsoDateTime;
  findings: Finding[];
  checks: CheckSummary[];
}

/** `FixOutcome` (serde `tag = "result"`): open a screen, or what was changed. */
export type FixOutcome = { result: "navigate"; route: string } | { result: "applied"; summary: string };

export const checkupApi = {
  /** `config: null` uses the backend's defaults. */
  run: () => call<CheckupReport>("checkup_run", { config: null }),
  applyFix: (fix: Fix) => call<FixOutcome>("checkup_apply_fix", { fix }),
};
