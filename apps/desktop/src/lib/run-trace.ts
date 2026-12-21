// Per-step numbers for a run, built only from what was recorded: the
// gateway's request rows for each step and the run's tool executions.
// A value nobody reported stays `null` and is shown as "Not available".

import type { CliLaunchUsage, ContentPart, Role, RunDetail, RunStepUsage, ToolExecution } from "./api";
import { stepNumbers } from "./rewind";

export interface StepNumbers {
  step: number;
  /** Every request made for the step, oldest first (a failed one, then a retry). */
  requests: RunStepUsage[];
  /** Sums over the successful requests; `null` when none of them reported the value. */
  input: number | null;
  output: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
  /** Total model time over every request of the step. */
  modelMs: number | null;
  /** Time the step's tool calls took; `null` when it made none or one has not finished. */
  toolMs: number | null;
  /** Known cost; `null` when any successful request has no recorded cost. */
  cost: number | null;
  /** Successful requests whose cost was not recorded. */
  unpriced: number;
  failed: number;
}

export interface RunTotals {
  input: number | null;
  output: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
  modelMs: number | null;
  toolMs: number | null;
  /** Sum of the known costs. */
  knownCost: number | null;
  /** Requests whose cost is unknown: the known cost is then only a lower bound. */
  unpriced: number;
  requests: number;
  failed: number;
}

/** `a + b` where `null` means "not reported": only reported values add. */
function add(a: number | null, b: number | null): number | null {
  if (b == null) return a;
  return (a ?? 0) + b;
}

function ms(from: string, to: string): number {
  return Math.max(0, Date.parse(to) - Date.parse(from));
}

/** The step (1-based) each tool call id belongs to, from the transcript. */
export function callSteps(transcript: readonly { role: Role; content: ContentPart[] }[]): Map<string, number> {
  const steps = stepNumbers(transcript);
  const out = new Map<string, number>();
  transcript.forEach((m, i) => {
    const step = steps[i];
    if (step == null) return;
    for (const p of m.content) if (p.type === "tool_call") out.set(p.id, step);
  });
  return out;
}

function toolTimes(executions: readonly ToolExecution[], steps: Map<string, number>): Map<number, number | null> {
  const out = new Map<number, number | null>();
  for (const e of executions) {
    const step = steps.get(e.call_id);
    if (step === undefined) continue;
    const prev = out.has(step) ? out.get(step)! : 0;
    // One unfinished call makes the step's tool time unknown, not shorter.
    out.set(step, prev === null || e.finished_at === null ? null : prev + ms(e.started_at, e.finished_at));
  }
  return out;
}

/** Numbers for every step that has a recorded request or tool call, by step. */
export function stepTrace(detail: Pick<RunDetail, "transcript" | "executions" | "trace">): Map<number, StepNumbers> {
  const tools = toolTimes(detail.executions, callSteps(detail.transcript));
  const out = new Map<number, StepNumbers>();
  const at = (step: number): StepNumbers => {
    let s = out.get(step);
    if (!s) {
      s = { step, requests: [], input: null, output: null, cacheRead: null, cacheWrite: null, modelMs: null, toolMs: null, cost: null, unpriced: 0, failed: 0 };
      out.set(step, s);
    }
    return s;
  };
  for (const r of detail.trace.model_requests) {
    const s = at(r.step);
    s.requests.push(r);
    s.modelMs = (s.modelMs ?? 0) + r.latency_ms;
    if (!r.success) {
      s.failed += 1;
      continue;
    }
    s.input = add(s.input, r.input_tokens);
    s.output = add(s.output, r.output_tokens);
    s.cacheRead = add(s.cacheRead, r.cache_read_tokens);
    s.cacheWrite = add(s.cacheWrite, r.cache_write_tokens);
    if (r.cost_usd == null) s.unpriced += 1;
    else s.cost = (s.cost ?? 0) + r.cost_usd;
  }
  for (const [step, time] of tools) at(step).toolMs = time;
  // A step with an unpriced request has no full cost.
  for (const s of out.values()) if (s.unpriced > 0) s.cost = null;
  return out;
}

/** The run's totals over every recorded request and tool call. */
export function runTotals(steps: Iterable<StepNumbers>): RunTotals {
  const t: RunTotals = { input: null, output: null, cacheRead: null, cacheWrite: null, modelMs: null, toolMs: null, knownCost: null, unpriced: 0, requests: 0, failed: 0 };
  for (const s of steps) {
    t.input = add(t.input, s.input);
    t.output = add(t.output, s.output);
    t.cacheRead = add(t.cacheRead, s.cacheRead);
    t.cacheWrite = add(t.cacheWrite, s.cacheWrite);
    t.modelMs = add(t.modelMs, s.modelMs);
    t.toolMs = add(t.toolMs, s.toolMs);
    for (const r of s.requests) {
      t.requests += 1;
      if (!r.success) t.failed += 1;
      else if (r.cost_usd == null) t.unpriced += 1;
      else t.knownCost = (t.knownCost ?? 0) + r.cost_usd;
    }
  }
  return t;
}

export interface CliTotals {
  input: number | null;
  output: number | null;
  /** Sum of the list-price estimates; `null` when any launch has none (a partial sum would read low). */
  apiListPrice: number | null;
  /** Sum of Claude Code's own estimates, under the same rule. */
  ownEstimate: number | null;
}

/** A sum that is only known while every part is, and never Infinity. */
const addAll = (sum: number | null, part: number | null) => {
  if (sum === null || part === null) return null;
  const total = sum + part;
  return Number.isFinite(total) ? total : null;
};

/** What external CLI launches reported, summed. Only reported values add. */
export function cliTotals(launches: readonly CliLaunchUsage[]): CliTotals {
  const t: CliTotals = { input: null, output: null, apiListPrice: launches.length > 0 ? 0 : null, ownEstimate: launches.length > 0 ? 0 : null };
  for (const l of launches) {
    t.input = add(t.input, l.input_tokens);
    t.output = add(t.output, l.output_tokens);
    t.apiListPrice = addAll(t.apiListPrice, l.api_list_price_usd);
    t.ownEstimate = addAll(t.ownEstimate, l.cli_estimate_usd);
  }
  return t;
}
