import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invalidationsFor, queryKeys, type QueryKeyPrefix } from "./events";
import { createInvalidator } from "./invalidation";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

/** A client with one mounted observer per key; counts backend reads per key. */
async function mounted(keys: readonly (readonly unknown[])[], readMs = 5) {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } });
  const reads = new Map<string, number>();
  const stops = keys.map((queryKey) => {
    const id = queryKey.join("/");
    const observer = new QueryObserver(client, {
      queryKey,
      queryFn: async () => {
        reads.set(id, (reads.get(id) ?? 0) + 1);
        await new Promise((r) => setTimeout(r, readMs));
        return reads.get(id);
      },
    });
    return observer.subscribe(() => undefined);
  });
  await vi.advanceTimersByTimeAsync(readMs + 1);
  reads.clear();
  return {
    client,
    reads: (id: string) => reads.get(id) ?? 0,
    total: () => [...reads.values()].reduce((a, b) => a + b, 0),
    stop: () => stops.forEach((s) => s()),
  };
}

describe("createInvalidator", () => {
  it("refreshes a single event at once", async () => {
    const app = await mounted([queryKeys.workCounts]);
    createInvalidator(app.client).add([queryKeys.work]);
    await vi.advanceTimersByTimeAsync(0);
    expect(app.reads("work/counts")).toBe(1);
    await vi.advanceTimersByTimeAsync(5000);
    expect(app.reads("work/counts")).toBe(1);
    app.stop();
  });

  it("refreshes the emergency stop at once, even in the middle of a burst of slow reads", async () => {
    const app = await mounted([queryKeys.workCounts, queryKeys.emergencyStop], 60_000);
    const invalidator = createInvalidator(app.client);
    invalidator.add([queryKeys.work]);
    invalidator.add([queryKeys.work]);
    invalidator.add(invalidationsFor({ kind: "emergency_stop" }));
    await vi.advanceTimersByTimeAsync(0);
    expect(app.reads("emergency-stop")).toBe(1);
    app.stop();
  });

  it("reads again after the last event of a burst, so nothing stays out of date", async () => {
    const app = await mounted([queryKeys.workCounts]);
    const invalidator = createInvalidator(app.client);
    for (let i = 0; i < 100; i++) invalidator.add([queryKeys.work]);
    await vi.advanceTimersByTimeAsync(0);
    expect(app.reads("work/counts")).toBe(1);
    await vi.advanceTimersByTimeAsync(5000);
    expect(app.reads("work/counts")).toBe(2);
    app.stop();
  });

  it("does not let one slow read hold up the others for longer than the limit", async () => {
    const app = await mounted([queryKeys.system], 60_000);
    const invalidator = createInvalidator(app.client, { gapMs: 250, maxWaitMs: 1000 });
    invalidator.add([queryKeys.system]);
    invalidator.add([queryKeys.system]);
    await vi.advanceTimersByTimeAsync(999);
    expect(app.reads("system")).toBe(1);
    await vi.advanceTimersByTimeAsync(2);
    expect(app.reads("system")).toBe(2);
    app.stop();
  });

  it("stops when disposed", async () => {
    const app = await mounted([queryKeys.workCounts]);
    const invalidator = createInvalidator(app.client);
    invalidator.add([queryKeys.work]);
    invalidator.add([queryKeys.work]);
    invalidator.dispose();
    invalidator.add([queryKeys.work]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(app.reads("work/counts")).toBe(1);
    app.stop();
  });

  // 50 runs, five events each, spread over two seconds.
  it("keeps the reads of a busy moment bounded by time, not by the number of events", async () => {
    const home = [queryKeys.workCounts, queryKeys.briefing, queryKeys.companyList, queryKeys.system, queryKeys.activityFeed([], 14), queryKeys.accounts, queryKeys.models];
    const kinds = ["agent_started", "agent_status_changed", "model_request_completed", "agent_status_changed", "agent_completed"];
    const burst = Array.from({ length: 250 }, (_, i) => invalidationsFor({ kind: kinds[i % kinds.length]! }));
    const play = async (add: (p: QueryKeyPrefix[]) => void) => {
      for (const prefixes of burst) {
        add(prefixes);
        await vi.advanceTimersByTimeAsync(8);
      }
      await vi.advanceTimersByTimeAsync(5000);
    };

    const before = await mounted(home);
    await play((prefixes) => prefixes.forEach((queryKey) => void before.client.invalidateQueries({ queryKey })));
    const after = await mounted(home);
    const invalidator = createInvalidator(after.client);
    await play((prefixes) => invalidator.add(prefixes));

    expect(before.total()).toBeGreaterThan(1000);
    // Two seconds of events at one refresh per 250 ms, plus the first and the last.
    expect(after.total()).toBeLessThanOrEqual(home.length * 10);
    before.stop();
    after.stop();
  });
});
