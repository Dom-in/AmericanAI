/**
 * AI Resources (aai-app: resources.rs; aai-workforce: models.rs `FallbackEntry`).
 * Same mirroring rules as `api.ts`.
 */
import { call, type AccountId, type AgentStatus, type CompanyId, type EmployeeId, type IsoDateTime, type ProviderAccount, type RunId, type TaskId, type UsageSummary } from "./api";

/** How the workforce reaches an account's models. `subscription`: the provider's official sign-in (ChatGPT plan). */
export type AccessKind = "api_key" | "subscription" | "open_endpoint" | "local_server" | "paired_computer" | "demo";

export interface Cooldown {
  until: IsoDateTime;
  /** The failure kind that started it, e.g. `rate_limited`. */
  reason_kind: string | null;
  reason: string | null;
  since: IsoDateTime | null;
}

export interface FailureCount {
  kind: string;
  count: number;
  last_at: IsoDateTime;
  last_message: string | null;
}

/** Only sources that are actually known exist. Provider rate-limit headers are not recorded. */
export type LimitSource = "configured_monthly_budget";

export interface LimitBar {
  source: LimitSource;
  limit_usd: number;
  /** Known spend in the window. */
  used_usd: number;
  /** Successful requests in the window whose cost is unknown. */
  requests_with_unknown_cost: number;
  window_start: IsoDateTime;
  resets_at: IsoDateTime;
  /** Share of the window elapsed (0..1): where spend would be at an even pace. */
  window_elapsed: number;
  reached: boolean;
}

export interface ResourceUse {
  run_id: RunId;
  employee_id: EmployeeId;
  employee_name: string;
  company_id: CompanyId | null;
  task_id: TaskId | null;
  task_title: string | null;
  model_id: string;
  status: AgentStatus;
  executing: boolean;
}

export interface ResourceModel {
  model_id: string;
  display_name: string;
  available: boolean;
  disabled: boolean;
}

export interface AccountResource {
  account: ProviderAccount;
  provider_name: string;
  local: boolean;
  access: AccessKind;
  cooldown: Cooldown | null;
  failures: FailureCount[];
  today: UsageSummary;
  /** Calendar month in UTC, the window budgets use. */
  month: UsageSummary;
  limits: LimitBar[];
  in_use: ResourceUse[];
  models: ResourceModel[];
}

export interface FallbackEntry {
  account_id: AccountId;
  /** A specific model, or `null` for any model the account offers. */
  model_id: string | null;
}

export interface ResourcesOverview {
  generated_at: IsoDateTime;
  day_start: IsoDateTime;
  month_start: IsoDateTime;
  failures_since: IsoDateTime;
  accounts: AccountResource[];
  fallback_order: FallbackEntry[];
  /** Always false in this build: no provider quota or remaining amount is known. */
  rate_limit_headers_recorded: boolean;
}

export interface SampleTask {
  task_kind?: string | null;
  tools?: boolean;
  vision?: boolean;
}

export interface PreviewStep {
  account_id: AccountId;
  account_name: string;
  model_id: string;
  provider_name: string;
  local: boolean;
  /** Position in the previewed order; `null` when the router added it after the listed entries. */
  listed_position: number | null;
}

export interface PreviewExclusion {
  account_name: string;
  model_id: string;
  reason: string;
}

export interface RoutingPreview {
  task_kind: string;
  steps: PreviewStep[];
  more: number;
  exclusions: PreviewExclusion[];
  summary: string;
}

export const resourcesApi = {
  overview: (utcOffsetMinutes: number) => call<ResourcesOverview>("resources_overview", { utcOffsetMinutes }),
  setFallbackOrder: (order: FallbackEntry[]) => call<null>("fallback_order_set", { order }),
  preview: (order: FallbackEntry[], sample: SampleTask) => call<RoutingPreview>("routing_preview", { order, sample }),
};
