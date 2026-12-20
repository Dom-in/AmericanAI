/**
 * What an employee is holding in its context, and "Compact now" (aai-app
 * context_meter.rs; src-tauri commands/context_meter.rs). Compacting is
 * audited as `run.compact`, calls no model and keeps the stored
 * conversation. Same mirroring rules as `api.ts`.
 */
import { call, type AgentStatus, type EmployeeId, type IsoDateTime, type RunId } from "./api";

/** A run, or whatever work the employee has under way. */
export type ContextTarget = { run: RunId } | { employee: EmployeeId };

/** aai-context `ContextPart`, in display order. */
export type ContextPart = "instructions" | "tools" | "files" | "tool_output" | "conversation" | "summary";

export interface ContextMeasure {
  shares: { part: ContextPart; tokens: number }[];
  total_tokens: number;
  source: "estimate" | "exact";
}

export interface ContextMeterData {
  run_id: RunId;
  employee_id: EmployeeId;
  status: AgentStatus;
  executing: boolean;
  /** Null when the employee works through an outside program, which keeps its own context. */
  measure: ContextMeasure | null;
  estimated: boolean;
  model_id: string | null;
  /** The most the model takes; null when not known. */
  window_tokens: number | null;
  omitted_messages: number;
  /** About how many tokens compacting would free; null when it is not worth it. */
  can_free_tokens: number | null;
  compact_requested: boolean;
  compacted_at: IsoDateTime | null;
}

export interface CompactResult {
  when: "now" | "next_step";
  /** An estimate. */
  frees_tokens: number;
}

export const contextMeterApi = {
  get: (target: ContextTarget) => call<ContextMeterData | null>("context_meter", { target }),
  compact: (runId: RunId) => call<CompactResult>("context_compact", { runId }),
};
