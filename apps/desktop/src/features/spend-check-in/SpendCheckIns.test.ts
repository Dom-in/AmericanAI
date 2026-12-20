import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { spendCheckInApi, type SpendCheckIn } from "@/lib/api-spend-check-in";
import { BUDGET_KEY } from "@/lib/budget";
import { SpendCheckInCard, SpendCheckIns } from "./SpendCheckIns";
import { SpendCheckInSetting } from "./SpendCheckInSetting";

const asked: SpendCheckIn = {
  task: "t1",
  task_title: "Write the report",
  company: "c1",
  amount_micros: 5_000_000,
  spent_micros: 5_120_000,
  unpriced_requests: 0,
  asked_at: "2026-12-20T10:00:00Z",
  answer: null,
  answered_by: null,
  answered_at: null,
};

/** Static markup with the given query results already loaded. */
function render(node: ReactElement, data: [readonly unknown[], unknown][] = []): string {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  for (const [key, value] of data) client.setQueryData(key, value);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, node)));
}
const card = (over: Partial<SpendCheckIn>) => render(createElement(SpendCheckInCard, { checkIn: { ...asked, ...over }, busy: false, onAnswer: () => {} }));

describe("spend check-in question", () => {
  it("says what was spent, why it asks, and offers both answers", () => {
    const html = card({});
    expect(html).toContain("$5.12");
    expect(html).toContain("$5.00");
    expect(html).toContain('href="/tasks/t1"');
    expect(html).toContain("Keep going</");
    expect(html).toContain("Keep it paused</");
    expect(html).not.toContain("at least");
  });

  it("calls the figure a lower bound when some costs are unknown", () => {
    const html = card({ unpriced_requests: 2 });
    expect(html).toContain("at least $5.12");
    expect(html).toContain("2 requests have no known price");
  });

  it("offers only to go on once the owner kept the task paused", () => {
    const html = card({ answer: "keep_paused" });
    expect(html).toContain("Keep going</");
    expect(html).not.toContain("Keep it paused</");
  });

  it("shows nothing when no task waits, or not the one asked about", () => {
    const key = [...BUDGET_KEY, "check-ins", "c1"];
    expect(render(createElement(SpendCheckIns, { companyId: "c1" }), [[key, []]])).toBe("");
    expect(render(createElement(SpendCheckIns, { companyId: "c1", taskId: "t2" }), [[key, [asked]]])).toBe("");
    expect(render(createElement(SpendCheckIns, { companyId: "c1", taskId: "t1" }), [[key, [asked]]])).toContain("Write the report");
  });
});

describe("spend check-in setting", () => {
  const setting = (amount: number | null) => render(createElement(SpendCheckInSetting, { companyId: "c1" }), [[[...BUDGET_KEY, "check-in-amount", "c1"], amount]]);

  it("says it is off until an amount is set, and can be turned off after", () => {
    expect(setting(null)).toContain("Off: no task stops to ask you");
    expect(setting(null)).not.toContain("Turn off");
    expect(setting(2_500_000)).toContain("Each task asks once at $2.50");
    expect(setting(2_500_000)).toContain("Turn off");
  });
});

describe("spend check-in commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("send the argument names the Rust commands take", async () => {
    await spendCheckInApi.amount("c1");
    expect(invoke).toHaveBeenLastCalledWith("spend_check_in_amount", { companyId: "c1" });
    const amount = { minor: 500, currency: "USD" };
    await spendCheckInApi.setAmount("c1", amount);
    expect(invoke).toHaveBeenLastCalledWith("spend_check_in_set", { companyId: "c1", amount });
    await spendCheckInApi.waiting("c1");
    expect(invoke).toHaveBeenLastCalledWith("spend_check_ins", { companyId: "c1" });
    await spendCheckInApi.answer("t1", "keep_going");
    expect(invoke).toHaveBeenLastCalledWith("spend_check_in_answer", { taskId: "t1", answer: "keep_going" });
  });
});
