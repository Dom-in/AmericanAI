import { expect, it } from "vitest";
import type { RunSummary } from "@/lib/api";
import { planAccountOf } from "./planAccount";

const run = (account_id: string) => ({ current_model: { account_id, model_id: "m", provider: "p", context_window: null } }) as RunSummary;
const chain = (target: object) => ({ steps: [{ id: "a", type: "try", target, max_attempts: 1, on_failure: [] }] }) as unknown as Parameters<typeof planAccountOf>[0];

it("takes the account at work now, then the saved order, then the latest run", () => {
  const saved = chain({ kind: "account", account_id: "saved", model_id: "m" });
  expect(planAccountOf(saved, { current_run: run("now"), recent_runs: [run("old")] })).toBe("now");
  expect(planAccountOf(saved, { current_run: null, recent_runs: [run("old")] })).toBe("saved");
  expect(planAccountOf(null, { current_run: null, recent_runs: [run("old")] })).toBe("old");
});

it("says nothing when the account is not known", () => {
  expect(planAccountOf(null, undefined)).toBeNull();
  expect(planAccountOf(chain({ kind: "provider", provider: "open_ai", model_id: "m" }), { current_run: null, recent_runs: [run("old")] })).toBeNull();
});
