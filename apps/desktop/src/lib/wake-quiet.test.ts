import { describe, expect, it } from "vitest";
import { quietLevel, quietMinutes, quietThresholdsValid, wakeRulesValid } from "./wake-quiet";

const t0 = Date.parse("2026-12-19T10:00:00Z");
const at = (minutes: number) => new Date(t0 - minutes * 60_000).toISOString();
const thresholds = { amber_minutes: 5, red_minutes: 15 };

describe("quiet levels", () => {
  it("reach each threshold at exactly N minutes", () => {
    expect(quietLevel(thresholds, at(4), t0)).toBe("normal");
    expect(quietLevel(thresholds, at(5), t0)).toBe("amber");
    expect(quietLevel(thresholds, at(14), t0)).toBe("amber");
    expect(quietLevel(thresholds, at(15), t0)).toBe("red");
  });

  it("treat progress in the future as fresh", () => {
    expect(quietMinutes(at(-3), t0)).toBe(0);
    expect(quietLevel(thresholds, at(-30), t0)).toBe("normal");
  });

  it("check thresholds as the backend does", () => {
    expect(quietThresholdsValid(thresholds)).toBe(true);
    expect(quietThresholdsValid({ amber_minutes: 0, red_minutes: 15 })).toBe(false);
    expect(quietThresholdsValid({ amber_minutes: 15, red_minutes: 15 })).toBe(false);
    expect(quietThresholdsValid({ amber_minutes: 5, red_minutes: 1441 })).toBe(false);
  });
});

describe("wake rules", () => {
  const rules = { timer_enabled: false, timer_interval_minutes: 60, cooldown_seconds: 30, max_concurrent_runs: 1 };
  it("accept the defaults and refuse values outside the bounds", () => {
    expect(wakeRulesValid(rules)).toBe(true);
    expect(wakeRulesValid({ ...rules, timer_interval_minutes: 4 })).toBe(false);
    expect(wakeRulesValid({ ...rules, cooldown_seconds: 86_401 })).toBe(false);
    expect(wakeRulesValid({ ...rules, max_concurrent_runs: 9 })).toBe(false);
    expect(wakeRulesValid({ ...rules, max_concurrent_runs: Number.NaN })).toBe(false);
  });
});
