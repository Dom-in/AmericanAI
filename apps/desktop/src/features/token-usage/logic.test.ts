import { describe, expect, it } from "vitest";
import { ADA_LOW_CACHE, BOB_CACHED, counts, MYSTERY, REPORT, RUN_BIG_TOOLS, SAVINGS, TASK_SMALL, THINKER } from "./fixtures.test-data";
import { barWidth, buildSuggestions, cacheHitRate, cacheText, costTotalNote, costView, groupsFor, percent, providersWithoutCacheReports, reportedNote, savingsTotals, thinkingCostShare, thinkingShare, thinkingText } from "./logic";

describe("rates", () => {
  it("computes the cache-hit rate only over requests that reported it", () => {
    expect(cacheHitRate(ADA_LOW_CACHE.counts)).toBeCloseTo(0.02);
    expect(cacheHitRate(counts())).toBeNull();
    expect(cacheHitRate(counts({ cache: { cached_input_tokens: 0, input_tokens_reported: 0, requests_reported: 0 } }))).toBeNull();
  });

  it("shows unreported cache and thinking as not reported, never 0", () => {
    expect(cacheText(counts())).toBe("not reported");
    expect(thinkingText(counts())).toBe("not reported");
    expect(cacheText(BOB_CACHED.counts)).toBe("40K (80%)");
  });

  it("computes thinking share of output", () => {
    expect(thinkingShare(MYSTERY.counts)).toBeCloseTo(0.8);
    expect(thinkingShare(counts())).toBeNull();
  });

  it("formats percentages", () => {
    expect(percent(0)).toBe("0%");
    expect(percent(0.004)).toBe("<1%");
    expect(percent(0.625)).toBe("63%");
  });

  it("notes partial reporting", () => {
    expect(reportedNote(3, 10)).toBe("reported by 3 of 10 requests");
    expect(reportedNote(10, 10)).toBeNull();
    expect(reportedNote(undefined, 10)).toBeNull();
  });
});

describe("cost", () => {
  it("never counts unknown prices as $0", () => {
    expect(costView(MYSTERY.counts)).toEqual({ text: "price unknown", note: null, unknown: true });
    expect(costView(counts({ requests: 0 })).text).toBe("—");
  });

  it("notes requests left out of a partial cost", () => {
    const v = costView(counts({ requests_with_unknown_cost: 3 }));
    expect(v.text).toBe("$1.50");
    expect(v.note).toBe("+ 3 requests with price unknown, not included");
  });

  it("explains the total when some prices are unknown", () => {
    expect(costTotalNote(REPORT.totals)).toBe("12 requests with price unknown are not included in this total.");
    expect(costTotalNote(counts())).toBeNull();
  });

  it("thinking cost share needs a known price and fully priced requests", () => {
    expect(thinkingCostShare(THINKER)).toBeCloseTo(0.75);
    expect(thinkingCostShare(MYSTERY)).toBeNull();
    expect(thinkingCostShare({ ...THINKER, counts: { ...THINKER.counts, requests_with_unknown_cost: 1 } })).toBeNull();
  });
});

describe("groups", () => {
  it("sorts by total tokens and drops empty groups", () => {
    const r = { ...REPORT, by_employee: [...REPORT.by_employee, { key: "z", label: "Zed", counts: counts({ requests: 0 }) }] };
    expect(groupsFor(r, "employee").map((g) => g.key)).toEqual(["emp-ada", "emp-bob", ""]);
    expect(groupsFor(REPORT, "model").map((g) => g.key)).toEqual(["o-think", "mystery-1"]);
  });

  it("lists providers that report no cached tokens", () => {
    expect(providersWithoutCacheReports(REPORT).map((g) => g.label)).toEqual(["Mistral"]);
  });
});

describe("suggestions", () => {
  const list = buildSuggestions(REPORT);
  const titles = list.map((s) => s.title);

  it("flags rarely cached employees, not well-cached ones", () => {
    expect(titles).toContain("Ada's prompts are rarely cached");
    expect(titles.some((t) => t.startsWith("Bob"))).toBe(false);
  });

  it("does not judge cache use on too little traffic", () => {
    const small = { ...ADA_LOW_CACHE, counts: { ...ADA_LOW_CACHE.counts, cache: { cached_input_tokens: 0, input_tokens_reported: 5_000, requests_reported: 2 } } };
    expect(buildSuggestions({ ...REPORT, by_employee: [small], by_model: [], top_consumers: [] })).toEqual([]);
  });

  it("uses cost share when the price is known, token share when it is not", () => {
    expect(titles).toContain("Thinking tokens are 75% of o-think's cost");
    expect(titles).toContain("Thinking tokens are 80% of mystery-1's output");
    expect(list.find((s) => s.kind === "thinking_tokens")?.detail).toContain("price is unknown");
  });

  it("flags large tool outputs only where measured", () => {
    const s = list.find((x) => x.kind === "large_tool_output");
    expect(s?.title).toBe('Large tool outputs in run "Fix login bug"');
    expect(s?.detail).toContain("one grep output was 30K tokens");
    expect(s?.detail).toContain("63% of its 80K input tokens");
    expect(list.some((x) => x.id.includes(TASK_SMALL.id))).toBe(false);
    expect(list.some((x) => x.id.includes(RUN_BIG_TOOLS.id))).toBe(true);
  });

  it("ranks by tokens involved", () => {
    const weights = list.map((s) => s.weight);
    expect([...weights].sort((a, b) => b - a)).toEqual(weights);
  });
});

describe("savings", () => {
  it("sums tokens and only the dollar estimates that exist", () => {
    expect(savingsTotals(SAVINGS)).toEqual({ tokens: 132_000, usd: 0.03, usdMissing: 1 });
    expect(savingsTotals({ ...SAVINGS, techniques: [SAVINGS.techniques[1]!] }).usd).toBeNull();
  });
});

describe("barWidth", () => {
  it("is relative to the largest value and safe at zero", () => {
    expect(barWidth(50, 100)).toBe("50%");
    expect(barWidth(5, 0)).toBe("0%");
  });
});
