import { describe, expect, it } from "vitest";
import type { AutomationView, RunOptions } from "@/lib/api-automations";
import { asksAboutMissed, changed, choices, possibleSources, RETRY_CHOICES, WAIT_CHOICES, waitUnit } from "./run-options";

const options: RunOptions = { missed: "run_once", retries: 2, first_wait_secs: 10, run_after: null };
const view = (id: string, company: string | null) => ({ workflow: { id, company } }) as unknown as AutomationView;

describe("when an automation runs", () => {
  it("offers the saved value even when it is not one of ours", () => {
    expect(choices(RETRY_CHOICES, 2)).toEqual([0, 1, 2, 3, 4, 5]);
    expect(choices(RETRY_CHOICES, 9)).toEqual([0, 1, 2, 3, 4, 5, 9]);
    expect(choices(WAIT_CHOICES, 30)).toEqual([10, 30, 60, 300, 900, 3600]);
  });

  it("says waits in whole units", () => {
    expect(waitUnit(10)).toEqual({ unit: "waitSeconds", count: 10 });
    expect(waitUnit(90)).toEqual({ unit: "waitSeconds", count: 90 });
    expect(waitUnit(3600)).toEqual({ unit: "waitMinutes", count: 60 });
  });

  it("offers only other automations of the same company", () => {
    const me = view("a", "c1");
    const all = [me, view("b", "c1"), view("c", "c2"), view("d", null)];
    expect(possibleSources(me, all).map((a) => a.workflow.id)).toEqual(["b"]);
  });

  it("asks about missed times only when its own schedule applies", () => {
    expect(asksAboutMissed(options)).toBe(true);
    expect(asksAboutMissed({ ...options, missed: null })).toBe(false);
    expect(asksAboutMissed({ ...options, run_after: "x" })).toBe(false);
  });

  it("notices every change", () => {
    expect(changed(options, { ...options })).toBe(false);
    for (const other of [{ missed: "skip" as const }, { retries: 0 }, { first_wait_secs: 60 }, { run_after: "x" }]) expect(changed(options, { ...options, ...other })).toBe(true);
  });
});
