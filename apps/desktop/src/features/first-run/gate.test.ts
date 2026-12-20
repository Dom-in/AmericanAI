import { describe, expect, it } from "vitest";
import { shouldShowFirstRun } from "./gate";

describe("first-run gate", () => {
  it("shows only on first launch with no company", () => {
    expect(shouldShowFirstRun(false, 0)).toBe(true);
    expect(shouldShowFirstRun(true, 0)).toBe(false);
    expect(shouldShowFirstRun(false, 2)).toBe(false);
    expect(shouldShowFirstRun(false, undefined)).toBe(false);
  });
});
