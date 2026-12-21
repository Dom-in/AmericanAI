import { describe, expect, it } from "vitest";
import type { AutomationHealth } from "@/lib/api-automations";
import { healthLine, REPEATED_FAILURES, shortReason } from "./health";

const base: AutomationHealth = {
  workflow_id: "w1",
  status: "healthy",
  failure_streak: 0,
  last_success_at: null,
  last_failure_at: null,
  last_error: null,
};

describe("healthLine", () => {
  it("shows nothing before any run finished", () => {
    expect(healthLine(undefined)).toBeNull();
    expect(healthLine(base)).toBeNull();
  });

  it("shows the last success alone when nothing failed", () => {
    const line = healthLine({ ...base, last_success_at: "2026-12-21T07:00:00Z" });
    expect(line).toEqual({ lastSuccessAt: "2026-12-21T07:00:00Z", lastFailureAt: null, reason: null, failingRepeatedly: false, streak: 0 });
  });

  it("keeps an older failure and its reason after a success, without the badge", () => {
    const line = healthLine({ ...base, last_success_at: "2026-12-21T07:00:00Z", last_failure_at: "2026-12-20T07:00:00Z", last_error: "HTTP 503" });
    expect(line?.reason).toBe("HTTP 503");
    expect(line?.failingRepeatedly).toBe(false);
  });

  it("says failing repeatedly from the third failure in a row", () => {
    const failing = { ...base, status: "failing" as const, last_failure_at: "2026-12-21T07:00:00Z", last_error: "disk full" };
    expect(healthLine({ ...failing, failure_streak: REPEATED_FAILURES - 1 })?.failingRepeatedly).toBe(false);
    expect(healthLine({ ...failing, failure_streak: REPEATED_FAILURES })?.failingRepeatedly).toBe(true);
    expect(healthLine({ ...failing, failure_streak: 7 })?.streak).toBe(7);
  });
});

describe("shortReason", () => {
  it("takes the first non-empty line", () => {
    expect(shortReason("\n  step fetch failed: timeout \nstack…")).toBe("step fetch failed: timeout");
  });
  it("is null for no or blank text", () => {
    expect(shortReason(null)).toBeNull();
    expect(shortReason("  \n ")).toBeNull();
  });
  it("cuts long text with an ellipsis", () => {
    const cut = shortReason("x".repeat(300), 10);
    expect(cut).toBe(`${"x".repeat(9)}…`);
  });
});
