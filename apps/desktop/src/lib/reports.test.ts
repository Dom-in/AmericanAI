import { describe, expect, it } from "vitest";
import { REPORT_KINDS } from "./api-reports";
import { REPORT_KIND, REPORT_PERIODS, columnLabel, formatCell, formatSeconds, isNumericCell } from "./reports";

describe("report presentation", () => {
  it("describes every report kind", () => {
    for (const k of REPORT_KINDS) expect(REPORT_KIND[k].description.length).toBeGreaterThan(0);
  });

  it("sends the preset names the backend expects", () => {
    // Mirrors aai-app reports::tests::preset_names_are_the_ones_the_screen_sends.
    expect(REPORT_PERIODS.map((p) => p.value)).toEqual(["today", "last7_days", "last30_days", "last90_days", "this_month", "last_month", "all_time"]);
  });

  it("never shows an unknown value as zero or blank", () => {
    expect(formatCell({ t: "unknown" })).toBe("unknown");
    expect(formatCell({ t: "money", v: 0 })).toBe("$0.00");
    expect(formatCell({ t: "money", v: 12.5 })).toBe("$12.50");
    expect(formatCell({ t: "percent", v: 0.255 })).toBe("25.5%");
    expect(formatCell({ t: "int", v: 1234 })).toBe("1,234");
    expect(formatCell({ t: "bool", v: false })).toBe("No");
    expect(formatCell({ t: "text", v: "Anthropic" })).toBe("Anthropic");
  });

  it("formats durations like the analytics crate", () => {
    expect(formatSeconds(8.24)).toBe("8.2s");
    expect(formatSeconds(367)).toBe("6m 7s");
    expect(formatSeconds(4 * 3600 + 300)).toBe("4h 5m");
    expect(formatSeconds(2 * 86_400 + 3 * 3600)).toBe("2d 3h");
    expect(formatSeconds(-1)).toBe("—");
  });

  it("labels columns with their units and aligns numbers", () => {
    expect(columnLabel("known_cost_usd")).toBe("Known cost ($)");
    expect(columnLabel("p50_latency_ms")).toBe("P50 latency (ms)");
    expect(columnLabel("requests")).toBe("Requests");
    expect(isNumericCell({ t: "money", v: 1 })).toBe(true);
    expect(isNumericCell({ t: "unknown" })).toBe(false);
  });
});
