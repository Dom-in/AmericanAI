import { describe, expect, it } from "vitest";
import { RUN_STATUS, isFinished, runCountsText, triggeredBy } from "./automations";

describe("automation presentation", () => {
  it("labels every run status and knows which are finished", () => {
    expect(Object.keys(RUN_STATUS)).toHaveLength(10);
    expect(isFinished("succeeded_silently")).toBe(true);
    expect(isFinished("waiting_approval")).toBe(false);
  });

  it("states counts only from stored runs", () => {
    expect(runCountsText({ total: 0, by_status: {} })).toBeNull();
    expect(runCountsText({ total: 3, by_status: { succeeded: 1, succeeded_silently: 1, failed: 1 } })).toBe("3 runs · 2 succeeded · 1 failed");
    expect(runCountsText({ total: 1, by_status: { succeeded: 1 } })).toBe("1 run · 1 succeeded");
  });

  it("says who started a run", () => {
    expect(triggeredBy("manual", "user:abc")).toBe("Run now, by you");
    expect(triggeredBy("schedule", null)).toBe("On schedule");
  });
});
