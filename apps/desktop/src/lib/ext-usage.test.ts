import { describe, expect, it } from "vitest";
import { usageLines, usageSeen } from "./ext-usage";

const NOW = new Date("2026-12-19T12:00:00Z");

describe("usageLines", () => {
  it("shows nothing when the CLI never reported", () => {
    expect(usageLines(null, NOW)).toEqual([]);
    expect(usageLines({ observed_at: NOW.toISOString(), windows: [] }, NOW)).toEqual([]);
    expect(usageSeen(null, NOW)).toBeNull();
  });

  it("shows only what was reported", () => {
    const lines = usageLines(
      {
        observed_at: "2026-12-19T11:00:00Z",
        windows: [
          { window: "five_hour", used_percent: 41.6, resets_at: "2026-12-19T14:30:00Z", limited: false },
          { window: "seven_day", used_percent: null, resets_at: null, limited: false },
          { window: "limit", used_percent: null, resets_at: "2026-12-19T12:20:00Z", limited: true },
        ],
      },
      NOW,
    );
    expect(lines[0]).toContain("five_hour");
    expect(lines[0]).toContain("42%");
    expect(lines[0]).toContain("3 h");
    expect(lines[1]).not.toContain("%");
    expect(lines[2]).toContain("limit");
    expect(lines[2]).toContain("20 min");
  });
});
