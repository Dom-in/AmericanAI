/** Presentation and checks for scoped pauses. Pure, so it is unit tested. */
import { MAX_PAUSE_HISTORY, MAX_PAUSE_TEXT, type PauseReason, type PauseRecord, type PauseScope } from "./api-pauses";
import { tr } from "./i18n";

export function sameScope(a: PauseScope, b: PauseScope): boolean {
  return a.kind === b.kind && a.id === b.id;
}

/** The active pause placed on exactly this scope, or null. A pause on a wider scope is not it. */
export function activePauseFor(pauses: readonly PauseRecord[] | undefined, scope: PauseScope): PauseRecord | null {
  return pauses?.find((p) => p.resumed_at === null && sameScope(p.scope, scope)) ?? null;
}

/** Why an employee is held, from `org_paused_employees`, or null when they are not. */
export function employeePause(paused: Readonly<Record<string, PauseReason>> | undefined, employeeId: string): PauseReason | null {
  return paused?.[employeeId] ?? null;
}

export type PauseTextProblem = "empty" | "tooLong" | null;

/** Mirrors aai-org `pause_text`: trimmed, at most `MAX_PAUSE_TEXT` characters, required for a pause reason. */
export function pauseTextProblem(text: string, required: boolean): PauseTextProblem {
  const trimmed = text.trim();
  if (required && trimmed.length === 0) return "empty";
  // Count characters (code points), as Rust's `chars().count()` does, not UTF-16 units.
  if ([...trimmed].length > MAX_PAUSE_TEXT) return "tooLong";
  return null;
}

/** A history request size the backend accepts: a whole number from 1 to `MAX_PAUSE_HISTORY`. */
export function historyLimit(wanted: number): number {
  if (!Number.isFinite(wanted)) return MAX_PAUSE_HISTORY;
  return Math.min(MAX_PAUSE_HISTORY, Math.max(1, Math.floor(wanted)));
}

/** Names for scope ids, from the company and its org view. */
export interface ScopeNames {
  company?: string;
  departments?: ReadonlyMap<string, string>;
  employees?: ReadonlyMap<string, string>;
}

/** "Company: Acme", "Department: Sales", "Employee: Ada"; the kind alone when the name is unknown. */
export function scopeText(scope: PauseScope, names: ScopeNames = {}): string {
  const kind = tr(`pauses.scope.${scope.kind}`, { company: "Company", department: "Department", employee: "Employee" }[scope.kind]);
  const name = scope.kind === "company" ? names.company : scope.kind === "department" ? names.departments?.get(scope.id) : names.employees?.get(scope.id);
  return name ? tr("pauses.scope.named", "{kind}: {name}", { kind, name }) : kind;
}

/**
 * Why `self` (an employee, department or company) is held, in words: its own pause,
 * or the wider pause that covers it, so the owner knows where to resume.
 */
export function heldBecause(hold: Pick<PauseReason, "scope" | "reason">, self: PauseScope, names: ScopeNames = {}): string {
  if (sameScope(hold.scope, self)) return tr("pauses.held.own", "Paused: {reason}", { reason: hold.reason });
  return tr("pauses.held.by", "Paused with {scope}. Reason: {reason}", { scope: scopeText(hold.scope, names), reason: hold.reason });
}

/** Newest first, as the backend sends it; kept stable if records arrive unordered. */
export function sortHistory(records: readonly PauseRecord[]): PauseRecord[] {
  const at = (r: PauseRecord) => Date.parse(r.paused_at) || 0;
  return [...records].sort((a, b) => at(b) - at(a) || b.id.localeCompare(a.id));
}

/** Active pauses first, then the rest of the history, each newest first. */
export function splitHistory(records: readonly PauseRecord[]): { active: PauseRecord[]; ended: PauseRecord[] } {
  const sorted = sortHistory(records);
  return { active: sorted.filter((r) => r.resumed_at === null), ended: sorted.filter((r) => r.resumed_at !== null) };
}

/** The department fields `departmentHold` needs. */
export interface DepartmentNode {
  id: string;
  parent_id: string | null;
}

/**
 * The active pause that holds a department: its own, one on a department above it
 * (the `parent_id` tree, as the backend checks it), or the company's. Own first, then
 * the nearest parent, then the company. Null when nothing holds it.
 */
export function departmentHold(pauses: readonly PauseRecord[] | undefined, departments: readonly DepartmentNode[], departmentId: string): PauseRecord | null {
  if (!pauses?.length) return null;
  const parents = new Map(departments.map((d) => [d.id, d.parent_id] as const));
  const seen = new Set<string>();
  for (let id: string | null | undefined = departmentId; id && !seen.has(id); id = parents.get(id)) {
    seen.add(id); // a cycle in bad data must not loop forever
    const own = activePauseFor(pauses, { kind: "department", id });
    if (own) return own;
  }
  return pauses.find((p) => p.resumed_at === null && p.scope.kind === "company") ?? null;
}
