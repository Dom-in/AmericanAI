/**
 * Server-state hooks. One hook per backend read; mutations live next to the
 * screens that use them. Freshness comes from backend events
 * (`useBackendEvents`), not from polling or short stale times.
 */
import { QueryClient, useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { api, BACKEND_EVENT, BACKEND_EVENTS_LAGGED, BACKEND_NOTIFICATION, hasBackend, type AccountId, type AppEvent, type AppNotification, type Bucket, type EventKind, type Preferences, type TaskFilter, type UsageGroup } from "./api";
import { auditApi } from "./api-audit";
import { planningApi } from "./api-planning";
import { projectsApi } from "./api-projects";
import { AUDIT_PAGE_SIZE, auditQuery, type AuditFilters } from "./audit";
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
    track(
      listen<AppNotification>(BACKEND_NOTIFICATION, ({ payload }) => {
        void client.invalidateQueries({ queryKey: queryKeys.notifications });
        // Only what needs the owner interrupts; everything else waits in the bell.
        if (payload.kind === "approval_needed") toast("info", payload.title, "An employee is waiting for your decision. Open Reviews to allow or deny it.");
        else if (payload.severity === "critical") toast("error", payload.title, payload.body);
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

/** The audit trail, newest first, paged by sequence number. */
export const useAuditLog = (filters: AuditFilters) =>
  useInfiniteQuery({
    queryKey: queryKeys.auditLog(filters),
    queryFn: ({ pageParam }) => auditApi.auditList(auditQuery(filters, pageParam, AUDIT_PAGE_SIZE)),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => last.next_before_seq,
  });
/** The last verification of the audit trail; changes only when it is verified again. */
export const useAuditIntegrity = () => useQuery({ queryKey: queryKeys.auditIntegrity, queryFn: auditApi.auditIntegrity, enabled: hasBackend() });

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

// ---- companies, organisation, tasks, work -----------------------------------

export const useCompanies = () => useQuery({ queryKey: queryKeys.companyList, queryFn: api.companiesList });
export const useCompanyTemplates = () => useQuery({ queryKey: queryKeys.companyTemplates, queryFn: api.companyTemplates });
export const useCompanyTemplate = (id: string | null) =>
  useQuery({ queryKey: queryKeys.companyTemplate(id ?? ""), queryFn: () => api.companyTemplate(id as string), enabled: !!id });
export const useCompanyOverview = (id: string | null) =>
  useQuery({ queryKey: queryKeys.companyOverview(id ?? ""), queryFn: () => api.companyOverview(id as string), enabled: !!id });
export const useOrgView = (companyId: string | null, includeRetired = false) =>
  useQuery({ queryKey: queryKeys.orgView(companyId ?? "", includeRetired), queryFn: () => api.orgView(companyId as string, includeRetired), enabled: !!companyId });
export const useEmployeeProfile = (id: string | null) =>
  useQuery({ queryKey: queryKeys.employeeProfile(id ?? ""), queryFn: () => api.employeeProfile(id as string), enabled: !!id });

export const useTasks = (filter: TaskFilter, enabled = true) => useQuery({ queryKey: queryKeys.taskList(filter), queryFn: () => api.tasksList(filter), enabled });
export const useBoard = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskBoard(companyId ?? ""), queryFn: () => api.taskBoard(companyId as string), enabled: !!companyId });
export const useTask = (id: string | null) => useQuery({ queryKey: queryKeys.taskDetail(id ?? ""), queryFn: () => api.taskGet(id as string), enabled: !!id });
export const useAssignmentProposals = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskProposals(companyId ?? ""), queryFn: () => api.assignmentProposals(companyId as string, 10), enabled: !!companyId });

export const useProjects = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.projectList(companyId ?? ""), queryFn: () => projectsApi.projectsList(companyId as string), enabled: !!companyId });
export const useProject = (id: string | null) =>
  useQuery({ queryKey: queryKeys.projectDetail(id ?? ""), queryFn: () => projectsApi.projectGet(id as string), enabled: !!id });

export const useWorkCounts = () => useQuery({ queryKey: queryKeys.workCounts, queryFn: api.workCounts });
export const useBriefing = () => useQuery({ queryKey: queryKeys.briefing, queryFn: api.briefing });
export const useAgentRuns = (companyId: string | null) => useQuery({ queryKey: queryKeys.agentRuns(companyId), queryFn: () => api.agentRuns(companyId, 20) });
export const useRun = (id: string | null) => useQuery({ queryKey: queryKeys.run(id ?? ""), queryFn: () => api.runGet(id as string), enabled: !!id });

export const useApprovalsPending = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.approvalsPending(companyId), queryFn: () => api.approvalsPending(companyId) });
export const useApprovalsDecided = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.approvalsDecided(companyId), queryFn: () => api.approvalsDecided(companyId, 20) });
export const useReviewsPending = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.reviewsPending(companyId), queryFn: () => api.reviewsPending(companyId) });

export const useNotifications = (enabled: boolean) => useQuery({ queryKey: queryKeys.notificationList, queryFn: () => api.notificationsList(false, 40), enabled });
export const useUnreadNotifications = () => useQuery({ queryKey: queryKeys.notificationCount, queryFn: api.notificationsUnreadCount });

export function usePlanningSessions(companyId: string) {
  return useQuery({ queryKey: queryKeys.planningSessions(companyId), queryFn: () => planningApi.sessions(companyId) });
}

export function usePlanningSession(id: string | null) {
  return useQuery({ queryKey: queryKeys.planningSession(id ?? ""), queryFn: () => planningApi.session(id ?? ""), enabled: id !== null });
}
