import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { EVENT_KINDS } from "./api";
import { invalidateAllPrefixes, invalidationsFor, queryKeys } from "./events";

const prefixes = (kind: string) => invalidationsFor({ kind }).map((p) => p.join("/"));

describe("invalidationsFor", () => {
  it("always refreshes the activity feed, because every event is logged", () => {
    for (const kind of EVENT_KINDS) expect(prefixes(kind)).toContain("activity");
    expect(prefixes("a_kind_from_a_newer_backend")).toEqual(["activity", "system"]);
  });

  it("refreshes usage, account health and model verification after a request", () => {
    expect(prefixes("model_request_completed")).toEqual(expect.arrayContaining(["usage", "accounts", "models"]));
  });

  it("cascades an account removal to its models", () => {
    expect(prefixes("account_removed")).toEqual(expect.arrayContaining(["accounts", "models"]));
  });

  it("is precise: unrelated state is left alone", () => {
    expect(prefixes("account_health_changed")).not.toContain("models");
    expect(prefixes("account_health_changed")).not.toContain("usage");
    expect(prefixes("settings_changed")).not.toContain("accounts");
    expect(prefixes("emergency_stop")).toContain("emergency-stop");
    expect(prefixes("emergency_stop")).not.toContain("usage");
    expect(prefixes("emergency_stop")).toContain("work");
    expect(prefixes("employee_hired")).not.toContain("accounts");
    // Workflow events have no screens in this build: only the feed changes.
    expect(prefixes("workflow_completed")).toEqual(["activity", "system"]);
  });

  it("refreshes the organisation, tasks and work screens from their events", () => {
    expect(prefixes("employee_hired")).toEqual(expect.arrayContaining(["org", "companies"]));
    expect(prefixes("task_status_changed")).toEqual(expect.arrayContaining(["tasks", "reviews", "work"]));
    expect(prefixes("agent_status_changed")).toEqual(expect.arrayContaining(["work", "tasks"]));
    // A new approval request arrives as a blocked agent; a decision as a task update.
    expect(prefixes("agent_blocked")).toContain("approvals");
    expect(prefixes("task_updated")).toContain("approvals");
    expect(prefixes("agent_status_changed")).not.toContain("approvals");
  });

  it("never touches conversations: those are updated by the turn stream itself", () => {
    for (const kind of EVENT_KINDS) expect(prefixes(kind)).not.toContain("conversations");
  });
});

describe("query keys", () => {
  it("are hierarchical, so a prefix invalidates exactly its family", async () => {
    const client = new QueryClient();
    const since = "2026-03-10T00:00:00.000Z";
    client.setQueryData(queryKeys.usageSummary(since, null), 1);
    client.setQueryData(queryKeys.usageBreakdown(since, "model"), 2);
    client.setQueryData(queryKeys.accounts, 3);
    client.setQueryData(queryKeys.conversationThread("c1"), 4);
    await client.invalidateQueries({ queryKey: queryKeys.usage });
    const stale = (key: readonly unknown[]) => client.getQueryState(key)?.isInvalidated;
    expect(stale(queryKeys.usageSummary(since, null))).toBe(true);
    expect(stale(queryKeys.usageBreakdown(since, "model"))).toBe(true);
    expect(stale(queryKeys.accounts)).toBe(false);
    expect(stale(queryKeys.conversationThread("c1"))).toBe(false);
  });

  it("give the activity feed a stable key regardless of filter order", () => {
    expect(queryKeys.activityFeed(["models_discovered", "account_connected"], 50)).toEqual(queryKeys.activityFeed(["account_connected", "models_discovered"], 50));
  });

  it("resynchronise everything event-driven after dropped events", () => {
    const all = invalidateAllPrefixes().map((p) => p.join("/"));
    expect(all).toEqual(expect.arrayContaining(["accounts", "models", "usage", "activity", "settings", "emergency-stop", "companies", "org", "tasks", "work", "approvals", "reviews", "notifications"]));
  });
});
