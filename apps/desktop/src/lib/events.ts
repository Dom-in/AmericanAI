/**
 * Maps backend events to the server-state they make stale.
 *
 * The backend pushes every domain event to the webview; the UI never polls.
 * Query keys are hierarchical (see `queryKeys`), so invalidating a prefix
 * refetches exactly the queries that can have changed and nothing else.
 */
import type { AppEvent, EventKind } from "./api";

export const queryKeys = {
  catalog: ["catalog"] as const,
  accounts: ["accounts"] as const,
  models: ["models"] as const,
  localProbes: ["local", "probes"] as const,
  conversations: ["conversations"] as const,
  conversationList: ["conversations", "list"] as const,
  conversationThread: (id: string) => ["conversations", "thread", id] as const,
  usage: ["usage"] as const,
  usageSummary: (since: string, accountId: string | null) => ["usage", "summary", since, accountId] as const,
  usageBreakdown: (since: string, by: string) => ["usage", "breakdown", since, by] as const,
  usageTimeseries: (since: string, bucket: string) => ["usage", "timeseries", since, bucket] as const,
  activity: ["activity"] as const,
  activityFeed: (kinds: readonly string[], pageSize: number) => ["activity", [...kinds].sort().join(","), pageSize] as const,
  settings: ["settings"] as const,
  emergencyStop: ["emergency-stop"] as const,
  system: ["system"] as const,
};

export type QueryKeyPrefix = readonly string[];

const K = queryKeys;

const BY_KIND: Partial<Record<EventKind, QueryKeyPrefix[]>> = {
  account_connected: [K.accounts, K.localProbes],
  account_updated: [K.accounts, K.models, K.localProbes],
  // Removing an account cascades to its models.
  account_removed: [K.accounts, K.models, K.localProbes],
  account_health_changed: [K.accounts],
  // Discovery also records a successful contact on the account.
  models_discovered: [K.models, K.accounts],
  // A request writes a usage row, touches account health and marks the model verified.
  model_request_completed: [K.usage, K.accounts, K.models],
  model_fallback: [K.usage, K.accounts],
  settings_changed: [K.settings],
  emergency_stop: [K.emergencyStop],
  emergency_resume: [K.emergencyStop],
};

/**
 * Query-key prefixes to invalidate for one event. Every event is appended to
 * the event log, so the activity feed is always included. Kinds this build has
 * no screens for (companies, employees, tasks...) only refresh the feed.
 */
export function invalidationsFor(event: Pick<AppEvent, "kind">): QueryKeyPrefix[] {
  return [K.activity, K.system, ...(BY_KIND[event.kind as EventKind] ?? [])];
}

/** Everything event-driven, for when the backend reports that events were dropped. */
export function invalidateAllPrefixes(): QueryKeyPrefix[] {
  return [K.activity, K.system, K.accounts, K.models, K.localProbes, K.usage, K.settings, K.emergencyStop, K.conversations];
}
