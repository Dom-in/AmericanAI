/**
 * Server-state hooks. One hook per backend read; mutations live next to the
 * screens that use them. Freshness comes from backend events
 * (`useBackendEvents`), not from polling or short stale times.
 */
import { QueryClient, useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { api, BACKEND_EVENT, BACKEND_EVENTS_LAGGED, hasBackend, type AccountId, type AppEvent, type Bucket, type EventKind, type Preferences, type UsageGroup } from "./api";
import { invalidateAllPrefixes, invalidationsFor, queryKeys } from "./events";
import { toast } from "./toast";

export const DEFAULT_PREFERENCES: Preferences = { theme: "dark", accent: "cobalt", pinned: [], nav_collapsed: false };

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        // Data changes only when the backend says so; see useBackendEvents.
        staleTime: Infinity,
        gcTime: 10 * 60_000,
        retry: false,
        refetchOnWindowFocus: false,
      },
    },
  });
}

/** Subscribe to backend events for the lifetime of the app and invalidate what each one makes stale. */
export function useBackendEvents(): void {
  const client = useQueryClient();
  useEffect(() => {
    if (!hasBackend()) return;
    let disposed = false;
    const unlisten: (() => void)[] = [];
    const track = (p: Promise<() => void>) =>
      void p.then((off) => (disposed ? off() : unlisten.push(off))).catch((e: unknown) => toast("error", "Live updates unavailable", String(e)));

    track(
      listen<AppEvent>(BACKEND_EVENT, ({ payload }) => {
        for (const queryKey of invalidationsFor(payload)) void client.invalidateQueries({ queryKey });
      }),
    );
    track(
      listen<number>(BACKEND_EVENTS_LAGGED, () => {
        for (const queryKey of invalidateAllPrefixes()) void client.invalidateQueries({ queryKey });
      }),
    );
    return () => {
      disposed = true;
      unlisten.forEach((off) => off());
    };
  }, [client]);
}

export const useCatalog = () => useQuery({ queryKey: queryKeys.catalog, queryFn: api.providerCatalog });
export const useAccounts = () => useQuery({ queryKey: queryKeys.accounts, queryFn: api.accountsList });
export const useModels = () => useQuery({ queryKey: queryKeys.models, queryFn: () => api.modelsList() });
export const useConversations = () => useQuery({ queryKey: queryKeys.conversationList, queryFn: api.conversationsList });
export const useSystemInfo = () => useQuery({ queryKey: queryKeys.system, queryFn: api.systemInfo });
export const useEmergencyStop = () => useQuery({ queryKey: queryKeys.emergencyStop, queryFn: api.emergencyStopGet });

export const useConversationThread = (id: string | undefined) =>
  useQuery({ queryKey: queryKeys.conversationThread(id ?? ""), queryFn: () => api.conversationGet(id as string), enabled: !!id });

export const useUsageSummary = (since: string, accountId: AccountId | null = null) =>
  useQuery({ queryKey: queryKeys.usageSummary(since, accountId), queryFn: () => api.usageSummary(since, accountId ?? undefined) });

export const useUsageBreakdown = (since: string, by: UsageGroup) =>
  useQuery({ queryKey: queryKeys.usageBreakdown(since, by), queryFn: () => api.usageBreakdown(since, by) });

export const useUsageTimeseries = (since: string, bucket: Bucket, offsetMinutes: number) =>
  useQuery({ queryKey: queryKeys.usageTimeseries(since, bucket), queryFn: () => api.usageTimeseries(since, bucket, offsetMinutes) });

/** The event log, newest first, paged. Invalidated by every backend event, so it is live. */
export const useActivity = (kinds: readonly EventKind[], pageSize: number) =>
  useInfiniteQuery({
    queryKey: queryKeys.activityFeed(kinds, pageSize),
    queryFn: ({ pageParam }) => api.activityList({ limit: pageSize, before: pageParam, kinds: [...kinds] }),
    initialPageParam: null as Awaited<ReturnType<typeof api.activityList>>["next"],
    getNextPageParam: (last) => last.next,
  });

export const useLocalProbes = () => useQuery({ queryKey: queryKeys.localProbes, queryFn: api.localProbeAll });

export function usePreferences() {
  return useQuery({ queryKey: queryKeys.settings, queryFn: api.settingsGet });
}

/** Save preferences optimistically so appearance changes feel instant; roll back on failure. */
export function useSavePreferences() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (next: Preferences) => api.settingsSet(next),
    onMutate: async (next) => {
      await client.cancelQueries({ queryKey: queryKeys.settings });
      const previous = client.getQueryData<Preferences>(queryKeys.settings);
      client.setQueryData(queryKeys.settings, next);
      return { previous };
    },
    onError: (error, _next, context) => {
      if (context?.previous) client.setQueryData(queryKeys.settings, context.previous);
      toast("error", "Could not save preferences", error.message);
    },
    onSuccess: (saved) => client.setQueryData(queryKeys.settings, saved),
  });
}

/** Current preferences plus an updater that merges a partial change. */
export function usePreferenceState() {
  const { data } = usePreferences();
  const save = useSavePreferences();
  const preferences = data ?? DEFAULT_PREFERENCES;
  const update = (patch: Partial<Preferences>) => save.mutate({ ...preferences, ...patch });
  return { preferences, update, loaded: data !== undefined };
}

export function useSetEmergencyStop() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (engaged: boolean) => api.emergencyStopSet(engaged),
    onSuccess: (state) => client.setQueryData(queryKeys.emergencyStop, state),
    onError: (error) => toast("error", "Emergency stop could not be changed", error.message),
  });
}
