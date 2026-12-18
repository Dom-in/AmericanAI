import { describe, expect, it } from "vitest";
import type { CapReading, Incident } from "./api-budget";
import { choicesFor, formatLimit, incidentUsed, limitInputValue, parseLimit, readingView } from "./budget";

const cap = { id: "c1", scope: { company: "co", employee: null }, period: "monthly" as const, limit: { metric: "money" as const, amount: { minor: 5000, currency: "USD" } }, updated_at: "2026-12-01T00:00:00Z", updated_by: "user:1" };
const reading = (over: Partial<CapReading>): CapReading => ({ cap, span: { start: "2026-12-01T00:00:00Z", end: "2027-01-01T00:00:00Z" }, cap_units: 50_000_000, recorded: 0, unknown_requests: 0, held: 0, held_unpriced: 0, ...over });

describe("readingView", () => {
  it("shows recorded plus held spend against the cap", () => {
    const v = readingView(reading({ recorded: 30_000_000, held: 10_000_000 }));
    expect(v.used).toBe("$40.00");
    expect(v.cap).toBe("$50.00");
    expect(v.pct).toBe(80);
    expect(v.tone).toBe("warn");
    expect(v.partlyUnknown).toBe(false);
  });
  it("never shows $0 when every request is unpriced", () => {
    const v = readingView(reading({ unknown_requests: 3 }));
    expect(v.used).toBe("Unknown");
    expect(v.pct).toBeNull();
    expect(v.unknownRequests).toBe(3);
  });
  it("marks a partly unpriced figure as a lower bound", () => {
    const v = readingView(reading({ recorded: 1_000_000, held_unpriced: 1 }));
    expect(v.used).toBe("at least $1.00");
    expect(v.partlyUnknown).toBe(true);
    expect(v.tone).toBe("warn");
  });
  it("is danger at or over the cap", () => {
    expect(readingView(reading({ recorded: 60_000_000 })).tone).toBe("danger");
  });
  it("shows tokens for token caps", () => {
    const tokenCap = { ...cap, limit: { metric: "tokens" as const, tokens: 1000 } };
    const v = readingView({ ...reading({ recorded: 250 }), cap: tokenCap, cap_units: 1000 });
    expect(v.used).toBe("250 tokens");
    expect(v.pct).toBe(25);
  });
});

describe("parseLimit", () => {
  it("reads dollars into cents", () => {
    expect(parseLimit("money", "12.5")).toEqual({ ok: true, limit: { metric: "money", amount: { minor: 1250, currency: "USD" } } });
    expect(parseLimit("money", "1,000")).toEqual({ ok: true, limit: { metric: "money", amount: { minor: 100000, currency: "USD" } } });
    // A decimal comma, as typed in Polish, German or French, is never read as thousands.
    expect(parseLimit("money", "12,50")).toEqual({ ok: true, limit: { metric: "money", amount: { minor: 1250, currency: "USD" } } });
    expect(parseLimit("money", "1,2,3").ok).toBe(false);
  });
  it("refuses bad, empty and zero amounts", () => {
    expect(parseLimit("money", "").ok).toBe(false);
    expect(parseLimit("money", "1.234").ok).toBe(false);
    expect(parseLimit("money", "-3").ok).toBe(false);
    expect(parseLimit("money", "0").ok).toBe(false);
    expect(parseLimit("tokens", "1.5").ok).toBe(false);
  });
  it("reads whole tokens", () => {
    expect(parseLimit("tokens", "200 000")).toEqual({ ok: true, limit: { metric: "tokens", tokens: 200000 } });
  });
  it("round-trips through the edit value", () => {
    expect(limitInputValue(cap.limit)).toBe("50.00");
    expect(formatLimit(cap.limit)).toBe("$50.00");
  });
});

describe("incidents", () => {
  it("offers only the choices the backend accepts", () => {
    expect(choicesFor("warning")).toEqual(["raise_and_resume", "dismiss"]);
    expect(choicesFor("hard_stop")).toEqual(["raise_and_resume", "keep_paused"]);
    expect(choicesFor("unpriced")).toEqual(["keep_paused"]);
  });
  it("shows unpriced use as unknown", () => {
    const i = { kind: "unpriced", metric: "money", used_units: 0, currency: "USD" } as Incident;
    expect(incidentUsed(i)).toBe("Unknown");
    expect(incidentUsed({ ...i, kind: "hard_stop", used_units: 2_500_000 })).toBe("$2.50");
  });
});
