/**
 * Spending caps and budget incidents (aai-budget model.rs, money.rs, period.rs;
 * src-tauri commands/budget.rs). Reading is open; every change is authorised by
 * the backend from the signed-in session and written to the audit trail.
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type Uuid } from "./api";

/** `Scope`: a whole company (`employee: null`) or one employee of it. */
export interface BudgetScope {
  company: CompanyId;
  employee: EmployeeId | null;
}
export type Period = "daily" | "monthly";
export type Metric = "money" | "tokens";
/** `Money`: an amount in minor units (cents for USD) and an ISO 4217 code. */
export interface Money {
  minor: number;
  currency: string;
}
/** `Limit`: serde `tag = "metric"`. */
export type Limit = { metric: "money"; amount: Money } | { metric: "tokens"; tokens: number };
export interface Span {
  start: IsoDateTime;
  end: IsoDateTime;
}
export interface Cap {
  id: Uuid;
  scope: BudgetScope;
  period: Period;
  limit: Limit;
  updated_at: IsoDateTime;
  updated_by: string;
}
/** `CapReading`: units are micros (millionths of a dollar) for money caps, tokens for token caps. */
export interface CapReading {
  cap: Cap;
  span: Span;
  cap_units: number;
  /** Known recorded usage; a lower bound when `unknown_requests > 0`. */
  recorded: number;
  /** Requests whose cost (money) or token count (tokens) was not recorded. */
  unknown_requests: number;
  held: number;
  /** Open reservations whose estimate had no price (money caps only). */
  held_unpriced: number;
}
/** `AuditData` (aai-budget model.rs). */
export interface BudgetAudit {
  action: string;
  resource_kind: string;
  resource_id: string;
  company_id: CompanyId;
  employee_id: EmployeeId | null;
  actor_id: string;
  actor_session_id: string;
  [extra: string]: unknown;
}
export interface CapChange {
  cap: Cap;
  previous: Cap | null;
  audit: BudgetAudit;
}
export type IncidentKind = "warning" | "hard_stop" | "unpriced";
export type ResolutionKind = "raise_and_resume" | "keep_paused" | "dismissed";
/** `Resolution`: serde `tag = "choice"`. */
export type Resolution = { choice: "raise_and_resume"; new_limit: Limit } | { choice: "keep_paused" } | { choice: "dismiss" };
export interface Incident {
  id: Uuid;
  scope: BudgetScope;
  kind: IncidentKind;
  period: Period;
  metric: Metric;
  span: Span;
  /** Stored cap amount (minor units or tokens) when the incident opened. */
  cap_amount: number;
  currency: string | null;
  /** Usage when it opened, in comparison units (micros or tokens). */
  used_units: number;
  opened_at: IsoDateTime;
  resolution: ResolutionKind | null;
  resolved_by: string | null;
  resolved_at: IsoDateTime | null;
  new_cap_amount: number | null;
  note: string | null;
}

/**
 * `SpendWarning`: a money cap whose known spend this period reached 70% or 85%.
 * Only recorded costs count; with `unpriced_requests > 0` the share is a lower bound.
 */
export interface SpendWarning {
  cap: Cap;
  span: Span;
  /** The highest threshold reached: 70 or 85. */
  threshold: number;
  /** Known spend as a whole percentage of the cap, rounded down. */
  known_pct: number;
  spent_micros: number;
  cap_micros: number;
  unpriced_requests: number;
}

export const budgetApi = {
  /** Caps of one company, or of every company when `companyId` is null. */
  caps: (companyId: CompanyId | null) => call<Cap[]>("budget_caps", { companyId }),
  /** Every cap that applies to a company (or one employee), with its use this period. */
  status: (companyId: CompanyId, employeeId: EmployeeId | null) => call<CapReading[]>("budget_status", { companyId, employeeId }),
  setCap: (scope: BudgetScope, period: Period, limit: Limit) => call<CapChange>("budget_set_cap", { scope, period, limit }),
  removeCap: (scope: BudgetScope, period: Period, metric: Metric) => call<Cap>("budget_remove_cap", { scope, period, metric }),
  setAllowUnpriced: (companyId: CompanyId, allow: boolean) => call<null>("budget_set_allow_unpriced", { companyId, allow }),
  /** Newest first. */
  incidents: (companyId: CompanyId | null, openOnly: boolean) => call<Incident[]>("budget_incidents", { companyId, openOnly }),
  /** Spend warnings nobody closed yet, for one company or every company. */
  spendWarnings: (companyId: CompanyId | null) => call<SpendWarning[]>("budget_spend_warnings", { companyId }),
  /** Close a warning's notice for its period (and any lower threshold). Changes no limit. */
  dismissSpendWarning: (capId: Uuid, periodStart: IsoDateTime, threshold: number) => call<null>("budget_dismiss_spend_warning", { capId, periodStart, threshold }),
  resolveIncident: (incidentId: Uuid, choice: Resolution, note: string | null) => call<Incident>("budget_resolve_incident", { incidentId, choice, note }),
};
