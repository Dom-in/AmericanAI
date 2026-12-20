import { describe, expect, it } from "vitest";
import type { CapReading } from "./api-budget";
import type { CostPreview, SpendMeter, TaskSpend } from "./api-cost";
import { meterView, previewView, spentView, tightestCap } from "./cost";

const model = { account_id: "acc", account_name: "Anthropic", model_id: "claude-x", model_name: "Claude X" };
const oneCall = { kind: "one_call" as const, input_tokens: 2000, output_reserve: 1024 };
const preview = (over: Partial<CostPreview>): CostPreview => ({ model, no_model: null, pricing: { input_per_mtok: 3, output_per_mtok: 15, source: "provider" }, basis: oneCall, cost: { low_usd: 0.006, high_usd: 0.02136 }, ...over });

const spend = (over: Partial<TaskSpend>): TaskSpend => ({
  requests: 0,
  failures: 0,
  input_tokens: 0,
  output_tokens: 0,
  cache_read_tokens: 0,
  cache_write_tokens: 0,
  known_cost_usd: 0,
  priced_requests: 0,
  unpriced_requests: 0,
  local_requests: 0,
  untokened_requests: 0,
  ...over,
});

const cap = (id: string, period: "daily" | "monthly") => ({ id, scope: { company: "c", employee: null }, period, limit: { metric: "money" as const, amount: { minor: 1000, currency: "USD" } }, updated_at: "2026-12-01T00:00:00Z", updated_by: "owner" });
const reading = (id: string, recorded: number, over: Partial<CapReading> = {}): CapReading => ({ cap: cap(id, "monthly"), span: { start: "2026-12-01T00:00:00Z", end: "2027-01-01T00:00:00Z" }, cap_units: 10_000_000, recorded, unknown_requests: 0, held: 0, held_unpriced: 0, ...over });

describe("cost preview", () => {
  it("shows a priced range with its price and basis", () => {
    const v = previewView(preview({}));
    expect(v.hasFigure).toBe(true);
    expect(v.estimate).toBe("$0.0060 – $0.0214");
    expect(v.price).toContain("from the AI service");
    expect(v.basis).toContain("one model call");
    expect(v.model).toBe("Anthropic · Claude X");
  });

  it("says price unknown instead of inventing a figure", () => {
    const v = previewView(preview({ pricing: null, cost: null }));
    expect(v.hasFigure).toBe(false);
    expect(v.estimate).toBe("price unknown");
    expect(v.price).toBe("price unknown");
    expect(v.estimate).not.toMatch(/\$|free/i);
  });

  it("labels a local model as no per-token charge, and a paid one never as free", () => {
    const local = previewView(preview({ pricing: { input_per_mtok: 0, output_per_mtok: 0, source: "local" }, cost: { low_usd: 0, high_usd: 0 } }));
    expect(local.estimate).toBe("local, no per-token charge");
    const zero = previewView(preview({ pricing: { input_per_mtok: 0, output_per_mtok: 0, source: "user" }, cost: { low_usd: 0, high_usd: 0 } }));
    expect(zero.estimate).toBe("$0.00");
    expect(zero.estimate).not.toMatch(/free/i);
  });

  it("states the past-tasks basis with its ranges", () => {
    const v = previewView(preview({ basis: { kind: "past_tasks", tasks: 3, input_low: 1000, input_high: 40000, output_low: 200, output_high: 200, requests_low: 2, requests_high: 9 } }));
    expect(v.basis).toContain("3 finished tasks");
    expect(v.basis).toContain("2 – 9 model calls");
    expect(v.basis).toContain("200 output tokens");
  });

  it("explains a missing model", () => {
    const v = previewView(preview({ model: null, no_model: "Assign the task to see its model and cost.", pricing: null, cost: null }));
    expect(v.model).toBeNull();
    expect(v.noModel).toContain("Assign");
    expect(v.hasFigure).toBe(false);
  });
});

describe("spend meter", () => {
  it("shows nothing yet before any request", () => {
    expect(spentView(spend({})).spent).toBe("nothing yet");
    expect(spentView(spend({})).tokens).toBeNull();
  });

  it("shows recorded spend with cache reads and writes", () => {
    const v = spentView(spend({ requests: 2, priced_requests: 2, known_cost_usd: 0.42, input_tokens: 12000, output_tokens: 2000, cache_read_tokens: 4000, cache_write_tokens: 1000 }));
    expect(v.spent).toBe("$0.42");
    expect(v.tokens).toContain("4K read from cache");
    expect(v.tokens).toContain("1K written to cache");
  });

  it("is a lower bound, or unknown, when prices are missing; never $0", () => {
    const some = spentView(spend({ requests: 3, priced_requests: 2, unpriced_requests: 1, known_cost_usd: 0.1 }));
    expect(some.spent).toBe("at least $0.10");
    expect(some.partlyUnknown).toBe(true);
    expect(some.notes[0]).toContain("1 request without a known price");
    const none = spentView(spend({ requests: 2, unpriced_requests: 2 }));
    expect(none.spent).toBe("price unknown");
  });

  it("labels local-only work as no per-token charge", () => {
    expect(spentView(spend({ requests: 1, local_requests: 1 })).spent).toBe("local, no per-token charge");
  });

  it("picks the tightest cap and warns at the gate's share", () => {
    const tight = tightestCap([reading("a", 1_000_000), reading("b", 8_500_000)]);
    expect(tight?.reading.cap.id).toBe("b");
    const m: SpendMeter = { spend: spend({ requests: 1, priced_requests: 1, known_cost_usd: 0.5 }), caps: [reading("a", 1_000_000), reading("b", 8_500_000)], warn_pct: 80 };
    const v = meterView(m);
    expect(v.cap).toBe("$8.50 of $10.00 this month (85%)");
    expect(v.capPct).toBe(85);
    expect(v.warning).toBe(true);
    expect(meterView({ ...m, caps: [] }).cap).toBeNull();
  });

  it("does not show a share when the cap's use is unknown", () => {
    const v = meterView({ spend: spend({}), caps: [reading("a", 0, { unknown_requests: 2 })], warn_pct: 80 });
    expect(v.capPct).toBeNull();
    expect(v.warning).toBe(false);
    expect(v.cap).toContain("Unknown");
  });
});
