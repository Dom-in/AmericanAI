/**
 * Turns a burst of backend events into few refetches.
 *
 * Each event makes several query prefixes stale, and every refetch reads the
 * backend again. With many employees working, events arrive faster than the
 * reads they ask for finish. So: the first event after a quiet moment refreshes
 * at once, and what arrives while that refresh runs (or within `gapMs`) is
 * collected and refreshed once, each prefix a single time. The last event is
 * always followed by a refresh, so no screen is left on old data.
 */
import type { QueryClient } from "@tanstack/react-query";
import { queryKeys, type QueryKeyPrefix } from "./events";

export interface InvalidatorOptions {
  /** Shortest time between two refreshes, in ms. */
  gapMs?: number;
  /** Longest time a slow read may hold up the next refresh, in ms. */
  maxWaitMs?: number;
}

export interface Invalidator {
  /** Mark prefixes stale: now when idle, else with the next refresh. The emergency stop never waits. */
  add(prefixes: readonly QueryKeyPrefix[]): void;
  /** Stop, dropping what is still waiting. */
  dispose(): void;
}

export function createInvalidator(client: Pick<QueryClient, "invalidateQueries">, { gapMs = 250, maxWaitMs = 1000 }: InvalidatorOptions = {}): Invalidator {
  const waiting = new Map<string, QueryKeyPrefix>();
  let busy = false;
  let disposed = false;

  const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

  const refresh = async (): Promise<void> => {
    busy = true;
    while (waiting.size > 0 && !disposed) {
      const prefixes = [...waiting.values()];
      waiting.clear();
      // invalidateQueries settles when the refetches do; a failed read is shown by its own screen.
      const reads = Promise.allSettled(prefixes.map((queryKey) => client.invalidateQueries({ queryKey })));
      await Promise.all([sleep(gapMs), Promise.race([reads, sleep(maxWaitMs)])]);
    }
    busy = false;
  };

  return {
    add(prefixes) {
      if (disposed) return;
      if (prefixes.includes(queryKeys.emergencyStop)) void client.invalidateQueries({ queryKey: queryKeys.emergencyStop });
      for (const prefix of prefixes) if (prefix !== queryKeys.emergencyStop) waiting.set(JSON.stringify(prefix), prefix);
      if (!busy) void refresh();
    },
    dispose() {
      disposed = true;
      waiting.clear();
    },
  };
}
