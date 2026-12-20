import { describe, expect, it } from "vitest";
import { costView } from "./cost";

describe("recorded cost", () => {
  it("shows the plain sum when every price is known", () => {
    expect(costView({ known_cost_usd: 12.5, requests_with_unknown_cost: 0 })).toEqual({ text: "$12.50", note: null });
    expect(costView({ known_cost_usd: 0, requests_with_unknown_cost: 0 }).text).toBe("$0.00");
  });
  it("is a lower bound when some prices are missing", () => {
    expect(costView({ known_cost_usd: 12.5, requests_with_unknown_cost: 9 })).toEqual({ text: "at least $12.50", note: "9 requests without a known price" });
  });
  it("never reads as $0 when no price is known", () => {
    expect(costView({ known_cost_usd: 0, requests_with_unknown_cost: 1 })).toEqual({ text: "Unknown", note: "1 request without a known price" });
  });
});
