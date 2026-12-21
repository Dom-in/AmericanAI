import { describe, expect, it } from "vitest";
import type { RunDetail, RunStepUsage, ToolExecution } from "./api";
import { cliTotals, runTotals, stepTrace } from "./run-trace";

const req = (step: number, over: Partial<RunStepUsage> = {}): RunStepUsage => ({
  step,
  at: "2026-12-20T10:00:00Z",
  account_id: "a1",
  model_id: "m",
  input_tokens: 100,
  output_tokens: 10,
  cache_read_tokens: null,
  cache_write_tokens: null,
  cost_usd: 0.01,
  latency_ms: 1000,
  success: true,
  error_kind: null,
  ...over,
});

const exec = (call_id: string, started: string, finished: string | null): ToolExecution => ({
  run_id: "r",
  call_id,
  tool: "read_file",
  arguments: {},
  effect: "read",
  status: finished ? "succeeded" : "started",
  result: null,
  started_at: started,
  finished_at: finished,
});

function detail(requests: RunStepUsage[], executions: ToolExecution[] = []): Pick<RunDetail, "transcript" | "executions" | "trace"> {
  return {
    transcript: [
      { role: "user", content: [{ type: "text", text: "go" }] },
      { role: "assistant", content: [{ type: "tool_call", id: "c1", name: "read_file", arguments: {} }] },
      { role: "tool", content: [{ type: "tool_result", call_id: "c1", content: "x", is_error: false }] },
      { role: "assistant", content: [{ type: "tool_call", id: "c2", name: "read_file", arguments: {} }] },
      { role: "tool", content: [{ type: "tool_result", call_id: "c2", content: "x", is_error: false }] },
    ],
    executions,
    trace: { model_requests: requests, cli_launches: [] },
  };
}

describe("stepTrace", () => {
  it("sums what was reported and keeps the rest unknown", () => {
    const s = stepTrace(detail([req(1, { cache_read_tokens: 80 })])).get(1)!;
    expect([s.input, s.output, s.cacheRead, s.cacheWrite]).toEqual([100, 10, 80, null]);
    expect(s.cost).toBeCloseTo(0.01);
    expect(s.modelMs).toBe(1000);
  });

  it("counts failed attempts' time but not their tokens", () => {
    const s = stepTrace(detail([req(1, { success: false, error_kind: "rate_limited", input_tokens: null, cost_usd: null, latency_ms: 300 }), req(1)])).get(1)!;
    expect(s.failed).toBe(1);
    expect(s.input).toBe(100);
    expect(s.modelMs).toBe(1300);
    expect(s.cost).toBeCloseTo(0.01);
  });

  it("has no step cost when a request's cost was not recorded", () => {
    const s = stepTrace(detail([req(1), req(1, { cost_usd: null })])).get(1)!;
    expect(s.cost).toBeNull();
    expect(s.unpriced).toBe(1);
  });

  it("puts tool time on the step that made the call; an unfinished call makes it unknown", () => {
    const steps = stepTrace(
      detail([], [exec("c1", "2026-12-20T10:00:00Z", "2026-12-20T10:00:02Z"), exec("c2", "2026-12-20T10:00:03Z", null)]),
    );
    expect(steps.get(1)!.toolMs).toBe(2000);
    expect(steps.get(2)!.toolMs).toBeNull();
    expect(steps.get(1)!.modelMs).toBeNull();
  });
});

describe("runTotals", () => {
  it("reports a known cost as a lower bound when some requests are unpriced", () => {
    const t = runTotals(stepTrace(detail([req(1), req(2, { cost_usd: null }), req(2, { success: false })])).values());
    expect(t.requests).toBe(3);
    expect(t.failed).toBe(1);
    expect(t.unpriced).toBe(1);
    expect(t.knownCost).toBeCloseTo(0.01);
    expect(t.input).toBe(200);
  });

  it("leaves everything unknown with nothing recorded", () => {
    const t = runTotals([]);
    expect([t.input, t.knownCost, t.modelMs]).toEqual([null, null, null]);
  });
});

describe("cliTotals", () => {
  const launch = (price: number | null, input: number | null, own: number | null = null) => ({
    at: "2026-12-20T10:00:00Z",
    agent_id: "claude-code",
    model_id: "m",
    input_tokens: input,
    output_tokens: 5,
    cache_read_tokens: null,
    cache_write_tokens: null,
    duration_ms: 1000,
    api_list_price_usd: price,
    cli_estimate_usd: own,
    models: [],
  });
  it("sums reported tokens and drops the estimate when one launch has none", () => {
    expect(cliTotals([launch(0.5, 10), launch(0.25, null)])).toEqual({ input: 10, output: 10, apiListPrice: 0.75, ownEstimate: null });
    expect(cliTotals([launch(0.5, 10), launch(null, 1)]).apiListPrice).toBeNull();
    expect(cliTotals([])).toEqual({ input: null, output: null, apiListPrice: null, ownEstimate: null });
  });
  it("keeps Claude Code's own estimate apart, and only when every launch has one", () => {
    expect(cliTotals([launch(null, 1, 0.5), launch(null, 1, 0.25)])).toMatchObject({ apiListPrice: null, ownEstimate: 0.75 });
    expect(cliTotals([launch(null, 1, 0.5), launch(null, 1)]).ownEstimate).toBeNull();
  });
  it("shows nothing rather than Infinity when huge figures add up", () => {
    const huge = Number.MAX_VALUE;
    expect(cliTotals([launch(huge, 1, huge), launch(huge, 1, huge)])).toMatchObject({ apiListPrice: null, ownEstimate: null });
  });
});
