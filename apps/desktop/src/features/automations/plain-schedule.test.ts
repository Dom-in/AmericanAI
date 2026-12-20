import { describe, expect, it } from "vitest";
import type { CostPreview } from "@/lib/api-cost";
import type { ScheduledTaskPreview, ScheduleSpec } from "@/lib/api-plain-schedule";
import { costLines, emptyWhen, problemText, specFromWhen, whenFromSpec, whenText, type WhenForm } from "./plain-schedule";

const form = (over: Partial<WhenForm>): WhenForm => ({ ...emptyWhen(), ...over });

describe("time picker", () => {
  it("keeps every schedule a sentence can produce", () => {
    const specs: ScheduleSpec[] = [
      { kind: "daily_at", time: "09:00" },
      { kind: "weekdays", time: "08:15" },
      { kind: "weekly", days: ["mon", "thu"], time: "17:30" },
      { kind: "every_hours", hours: 2 },
      { kind: "every_minutes", minutes: 15 },
      { kind: "cron", expression: "5 9 15 * *" },
    ];
    for (const spec of specs) expect(specFromWhen(whenFromSpec(spec))).toEqual(spec);
  });

  it("gives no schedule while something is missing or out of range", () => {
    for (const bad of [{ time: "" }, { time: "25:00" }, { repeat: "weekly", days: [] }, { repeat: "monthly", monthDay: 31 }, { repeat: "every_hours", every: 0 }, { repeat: "every_hours", every: 169 }, { repeat: "every_minutes", every: Number.NaN }] as Partial<WhenForm>[]) {
      expect(specFromWhen(form(bad)), JSON.stringify(bad)).toBeNull();
    }
  });

  it("says the schedule in words", () => {
    expect(whenText({ kind: "weekly", days: ["mon", "thu"], time: "09:00" })).toBe("Every Monday and Thursday at 09:00");
    expect(whenText({ kind: "weekdays", time: "09:00" })).toBe("Monday to Friday at 09:00");
    expect(whenText({ kind: "every_hours", hours: 1 })).toBe("Every hour");
    expect(whenText({ kind: "every_minutes", minutes: 15 })).toBe("Every 15 minutes");
    expect(whenText({ kind: "cron", expression: "5 9 15 * *" })).toBe("On day 15 of every month at 09:05");
    expect(whenText({ kind: "cron", expression: "*/5 * * * *" })).toBe("*/5 * * * *");
  });
});

it("every problem has its own words", () => {
  const plain = ["not_repeating", "missing_day", "missing_time", "missing_task", "more_than_one", "too_long"] as const;
  const texts = [...plain.map((kind) => problemText({ kind })), problemText({ kind: "bad_time", text: "25" }), problemText({ kind: "unsupported", text: "every other Monday" })];
  expect(new Set(texts).size).toBe(texts.length);
  for (const text of texts) expect(text).not.toMatch(/plainSchedule|\{/);
  expect(texts.at(-1)).toContain("every other Monday");
});

describe("cost", () => {
  const basis = { kind: "past_tasks", tasks: 3, input_low: 1, input_high: 2, output_low: 1, output_high: 2, requests_low: 1, requests_high: 2 } as const;
  const cost: CostPreview = { model: { account_id: "a", account_name: "Mock", model_id: "m", model_name: "fast" }, no_model: null, pricing: { input_per_mtok: 1, output_per_mtok: 2, source: "provider" }, basis, cost: { low_usd: 0.5, high_usd: 1 } };
  const preview = (over: Partial<ScheduledTaskPreview>): ScheduledTaskPreview => ({ next_runs: [], runs_per_month: 4, cost, month: { low_usd: 2, high_usd: 4 }, tools: [], paused: null, ...over });

  it("shows a run and a month with history", () => {
    const c = costLines(preview({}));
    expect(c.run).toContain("$0.50 – $1.00");
    expect(c.month).toContain("$2.00 – $4.00");
    expect(c.month).toContain("4 times");
  });

  it("never invents a figure", () => {
    const noHistory = costLines(preview({ month: null }));
    expect(noHistory.month).not.toContain("$");
    const noPrice = costLines(preview({ month: null, cost: { ...cost, pricing: null, cost: null } }));
    expect(noPrice.run).toBe("price unknown");
    const noModel = costLines(preview({ month: null, cost: { ...cost, model: null, no_model: "Nothing connected", pricing: null, cost: null } }));
    expect(noModel.run).toBe("Nothing connected");
  });
});
