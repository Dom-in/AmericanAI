/**
 * A task's cost before it runs and its spend while it runs (aai-app task_cost.rs,
 * aai-analytics task_cost.rs; src-tauri commands/task_cost.rs). Reading only.
 * Same mirroring rules as `api.ts`.
 */
import { call, type AccountId, type Pricing, type TaskId } from "./api";
import type { CapReading } from "./api-budget";

export interface PreviewModel {
  account_id: AccountId;
  account_name: string;
  model_id: string;
  model_name: string;
}

/** `TokenBasis`: serde `tag = "kind"`. */
export type TokenBasis =
  | {
      kind: "past_tasks";
      tasks: number;
      input_low: number;
      input_high: number;
      output_low: number;
      output_high: number;
      requests_low: number;
      requests_high: number;
    }
  | { kind: "one_call"; input_tokens: number; output_reserve: number };

export interface CostRange {
  low_usd: number;
  high_usd: number;
}

export interface CostPreview {
  model: PreviewModel | null;
  /** Why there is no model (no assignee, nothing usable), in English from the backend. */
  no_model: string | null;
  /** The model's registered price; null is "price unknown". */
  pricing: Pricing | null;
  basis: TokenBasis;
  /** Null when there is no model or its price is unknown. Never a guess. */
  cost: CostRange | null;
}

/** `TaskSpend` (aai-analytics): what a task's model requests recorded. */
export interface TaskSpend {
  requests: number;
  failures: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  known_cost_usd: number;
  priced_requests: number;
  /** Successful requests with no recorded cost: `known_cost_usd` is a lower bound. */
  unpriced_requests: number;
  /** Served by a local model: no per-token charge. */
  local_requests: number;
  untokened_requests: number;
}

export interface SpendMeter {
  spend: TaskSpend;
  /** Caps the budget gate checks for the task's company and assignee (period use, company-wide). */
  caps: CapReading[];
  warn_pct: number;
}

export const costApi = {
  preview: (taskId: TaskId) => call<CostPreview>("task_cost_preview", { taskId }),
  meter: (taskId: TaskId) => call<SpendMeter>("task_spend_meter", { taskId }),
};
