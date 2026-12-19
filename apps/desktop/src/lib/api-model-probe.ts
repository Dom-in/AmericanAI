/**
 * Local-model capability probe (aai-models `probe`, aai-app model_probe.rs,
 * src-tauri `model_probe_run` / `model_probe_results`). Only loopback
 * servers are probed; for a cloud model the answer is `not_run` and nothing
 * is sent. Same mirroring rules as `api.ts` (snake_case, `Option` as null).
 */
import { call, type AccountId, type IsoDateTime, type ProviderKind } from "./api";

/** `Verdict`. `error` means no usable answer, which says nothing about the model. */
export type ProbeVerdict = "passed" | "failed" | "error";

/** `CheckOutcome`. */
export interface ProbeCheck {
  verdict: ProbeVerdict;
  detail: string;
}

/** `ProbeConfig`. */
export interface ProbeConfig {
  context_bound: number;
  request_timeout_secs: number;
}

/** `ProbeReport` (with `ProbeChecks` flattened in). */
export interface ProbeReport {
  id: number;
  account_id: AccountId;
  provider: ProviderKind;
  model_id: string;
  tools: ProbeCheck;
  structured_output: ProbeCheck;
  context: { outcome: ProbeCheck; bound: number; passed_tokens: number | null; failed_at: number | null };
  speed: { outcome: ProbeCheck; tokens_per_sec: number | null; output_tokens: number | null; elapsed_ms: number };
  started_at: IsoDateTime;
  finished_at: IsoDateTime;
}

/** `ProbeRefusal` (serde tag `reason`). */
export type ProbeRefusal = { reason: "cloud_model"; provider: ProviderKind } | { reason: "not_loopback"; base_url: string } | { reason: "no_base_url" };

/** `ProbeRun` (serde tag `status`). */
export type ProbeRun = { status: "ran"; report: ProbeReport } | { status: "not_run"; refusal: ProbeRefusal; message: string };

/** Defaults of `ProbeConfig` and the bounds the backend clamps to. */
export const PROBE_DEFAULTS: ProbeConfig = { context_bound: 8192, request_timeout_secs: 120 };
export const CONTEXT_BOUNDS = { min: 1024, max: 131072 } as const;

export const modelProbeApi = {
  run: (accountId: AccountId, modelId: string, config?: ProbeConfig) =>
    call<ProbeRun>("model_probe_run", { accountId, modelId, config: config ?? null }),
  results: () => call<ProbeReport[]>("model_probe_results"),
};
