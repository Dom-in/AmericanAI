/**
 * Server-state hooks. One hook per backend read; mutations live next to the
 * screens that use them. Freshness comes from backend events
 * (`useBackendEvents`), not from polling or short stale times.
 */
import { QueryClient, useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect } from "react";
import { api, BACKEND_EVENT, BACKEND_EVENTS_LAGGED, BACKEND_NOTIFICATION, hasBackend, type AccountId, type AppEvent, type AppNotification, type Bucket, type EventKind, type Preferences, type TaskFilter, type UsageGroup } from "./api";
import { auditApi } from "./api-audit";
import { automationsApi } from "./api-automations";
import { backupsApi } from "./api-backups";
import { companyDeleteApi } from "./api-company-delete";
import { extensionsApi } from "./api-extensions";
import { learningApi } from "./api-learning";
import { reviewInboxApi } from "./api-review-inbox";
import { SESSION_LOCKED_EVENT, sessionApi } from "./api-session";
import { planningApi } from "./api-planning";
import { autopilotApi } from "./api-autopilot";
import { projectsApi } from "./api-projects";
import { teamApi } from "./api-team";
import { AUDIT_PAGE_SIZE, auditQuery, type AuditFilters } from "./audit";
import { invalidateAllPrefixes, invalidationsFor, queryKeys } from "./events";
import { createInvalidator } from "./invalidation";
import { deletedCompanyId, forgetCompanyQueries } from "./forgetCompany";
import { resourcesApi, type FallbackEntry, type SampleTask } from "./api-resources";
import { searchApi } from "./api-search";
import { dismissToast, toast } from "./toast";
import { t } from "@/lib/i18n";
import { backendLine } from "./backendText";

export const DEFAULT_PREFERENCES: Preferences = { theme: "dark", accent: "orange", pinned: [], nav_collapsed: false, show_all_features: false, auto_check_updates: null, last_seen_version: null };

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
    const stale = createInvalidator(client);
    const track = (p: Promise<() => void>) =>
      void p.then((off) => (disposed ? off() : unlisten.push(off))).catch((e: unknown) => toast("error", t("lib.liveUpdatesUnavailable"), String(e)));

    // The emergency stop's notice never times out (it is critical); it goes when the stop is turned off.
    const stopNotices: number[] = [];
    track(
      listen<AppEvent>(BACKEND_EVENT, ({ payload }) => {
        // A deleted company (here or in another window): stop asking about it before the rest is read again.
        const deleted = payload.kind === "company_deleted" ? deletedCompanyId(payload.payload) : null;
        if (deleted) forgetCompanyQueries(client, deleted);
        stale.add(invalidationsFor(payload));
        if (payload.kind === "emergency_resume") stopNotices.splice(0).forEach(dismissToast);
      }),
    );
    track(listen(SESSION_LOCKED_EVENT, () => void client.invalidateQueries({ queryKey: queryKeys.session })));
    track(listen<number>(BACKEND_EVENTS_LAGGED, () => stale.add(invalidateAllPrefixes())));
    track(
      listen<AppNotification>(BACKEND_NOTIFICATION, ({ payload }) => {
        void client.invalidateQueries({ queryKey: queryKeys.notifications });
        // Only what needs the owner interrupts; everything else waits in the bell.
        if (payload.kind === "approval_needed") toast("info", backendLine(payload.title), t("lib.approvalNeeded"));
        else if (payload.severity === "critical") {
          const id = toast("error", backendLine(payload.title), backendLine(payload.body));
          if (isStopNotice(payload)) stopNotices.push(id);
        }
      }),
    );
    return () => {
      disposed = true;
      stale.dispose();
      unlisten.forEach((off) => off());
    };
  }, [client]);
}

/** The notice the emergency stop sends when it is turned on (aai-comms notification/mapping.rs). */
export function isStopNotice(n: Pick<AppNotification, "title">): boolean {
  return n.title === "Emergency stop activated";
}

export const useCatalog = () => useQuery({ queryKey: queryKeys.catalog, queryFn: api.providerCatalog });
export const useAccounts = () => useQuery({ queryKey: queryKeys.accounts, queryFn: api.accountsList });
export const useModels = () => useQuery({ queryKey: queryKeys.models, queryFn: () => api.modelsList() });
export const useConversations = () => useQuery({ queryKey: queryKeys.conversationList, queryFn: api.conversationsList });
export const useSystemInfo = () => useQuery({ queryKey: queryKeys.system, queryFn: api.systemInfo });
export const useEmergencyStop = () => useQuery({ queryKey: queryKeys.emergencyStop, queryFn: api.emergencyStopGet });

export const useConversationThread = (id: string | undefined) =>
  useQuery({ queryKey: queryKeys.conversationThread(id ?? ""), queryFn: () => api.conversationGet(id as string), enabled: !!id });

export const useUsageSummary = (since: string, accountId: AccountId | null = null, enabled = true) =>
  useQuery({ queryKey: queryKeys.usageSummary(since, accountId), queryFn: () => api.usageSummary(since, accountId ?? undefined), enabled });

export const useUsageBreakdown = (since: string, by: UsageGroup) =>
  useQuery({ queryKey: queryKeys.usageBreakdown(since, by), queryFn: () => api.usageBreakdown(since, by) });

export const useUsageTimeseries = (since: string, bucket: Bucket, offsetMinutes: number) =>
  useQuery({ queryKey: queryKeys.usageTimeseries(since, bucket), queryFn: () => api.usageTimeseries(since, bucket, offsetMinutes) });

/** Activity filters besides kinds: company, employee, task and a lower time bound. */
export interface ActivityFilters {
  company?: string | null;
  employee?: string | null;
  task?: string | null;
  since?: string | null;
}

/** The event log, newest first, paged. Invalidated by every backend event, so it is live. */
export const useActivity = (kinds: readonly EventKind[], pageSize: number, filters: ActivityFilters = {}) =>
  useInfiniteQuery({
    queryKey: queryKeys.activityFeed(kinds, pageSize, filters),
    queryFn: ({ pageParam }) => api.activityList({ limit: pageSize, before: pageParam, kinds: [...kinds], ...filters }),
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

/** Who is signed in and whether the app is locked. Refreshed by the lock event and by sign-in actions. */
export const useSessionState = () => useQuery({ queryKey: queryKeys.session, queryFn: sessionApi.state, enabled: hasBackend() });

export const useBackupStatus = () => useQuery({ queryKey: queryKeys.backupStatus, queryFn: backupsApi.status, enabled: hasBackend() });
export const useBackupList = () => useQuery({ queryKey: queryKeys.backupList, queryFn: backupsApi.list, enabled: hasBackend() });
export const useBackupHistory = () => useQuery({ queryKey: queryKeys.backupHistory, queryFn: () => backupsApi.history(20), enabled: hasBackend() });

/** AI Resources: accounts with health, usage, limits and who is using them; refreshed by account, model, agent and settings events. */
export const useResourcesOverview = (offsetMinutes: number) =>
  useQuery({ queryKey: queryKeys.resourcesOverview(offsetMinutes), queryFn: () => resourcesApi.overview(offsetMinutes), enabled: hasBackend() });
/** What the router would pick under a (draft) fallback order. Refreshed with the resources it depends on. */
export const useRoutingPreview = (order: FallbackEntry[], sample: SampleTask, enabled = true) =>
  useQuery({ queryKey: queryKeys.routingPreview(order, sample), queryFn: () => resourcesApi.preview(order, sample), enabled: enabled && hasBackend(), placeholderData: (previous) => previous });
/** Global search; results are short-lived, so they are fetched again whenever the palette asks. */
export const useGlobalSearch = (text: string, company: string | null, enabled: boolean) =>
  useQuery({ queryKey: ["search", text, company], queryFn: () => searchApi.search({ text, company, limit_per_kind: 6 }), enabled: enabled && hasBackend(), staleTime: 0, gcTime: 30_000, placeholderData: (previous) => previous });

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
      toast("error", t("lib.savePreferencesFailed"), error.message);
    },
    onSuccess: (saved) => client.setQueryData(queryKeys.settings, saved),
  });
}

/** Current preferences plus an updater that merges a partial change. */
export function usePreferenceState() {
  const { data } = usePreferences();
  const save = useSavePreferences();
  const preferences = data ?? DEFAULT_PREFERENCES;
  const { mutate } = save;
  // Stable until the stored preferences change, so callers' callbacks and memos are not rebuilt every render.
  const update = useCallback((patch: Partial<Preferences>) => mutate({ ...preferences, ...patch }), [mutate, preferences]);
  return { preferences, update, loaded: data !== undefined };
}

export function useSetEmergencyStop() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (engaged: boolean) => api.emergencyStopSet(engaged),
    onSuccess: (state) => client.setQueryData(queryKeys.emergencyStop, state),
    onError: (error) => toast("error", t("lib.stopChangeFailed"), error.message),
  });
}

// ---- companies, organisation, tasks, work -----------------------------------

export const useCompanies = () => useQuery({ queryKey: queryKeys.companyList, queryFn: api.companiesList });
export const useDeletedCompanies = () => useQuery({ queryKey: queryKeys.deletedCompanies, queryFn: companyDeleteApi.deleted });
export const useCompanyTemplates = () => useQuery({ queryKey: queryKeys.companyTemplates, queryFn: api.companyTemplates });
export const useCompanyTemplate = (id: string | null) =>
  useQuery({ queryKey: queryKeys.companyTemplate(id ?? ""), queryFn: () => api.companyTemplate(id as string), enabled: !!id });
export const useCompanyOverview = (id: string | null) =>
  useQuery({ queryKey: queryKeys.companyOverview(id ?? ""), queryFn: () => api.companyOverview(id as string), enabled: !!id });
export const useOrgView = (companyId: string | null, includeRetired = false) =>
  useQuery({ queryKey: queryKeys.orgView(companyId ?? "", includeRetired), queryFn: () => api.orgView(companyId as string, includeRetired), enabled: !!companyId });
export const useEmployeeProfile = (id: string | null) =>
  useQuery({ queryKey: queryKeys.employeeProfile(id ?? ""), queryFn: () => api.employeeProfile(id as string), enabled: !!id });
export const useMcpServers = () => useQuery({ queryKey: queryKeys.mcpServers, queryFn: extensionsApi.mcpServers });
export const useSkillPackages = () => useQuery({ queryKey: queryKeys.skillPackages, queryFn: extensionsApi.skillPackages });
export const useExtensionGrants = (companyId: string, employeeId: string | null) =>
  useQuery({ queryKey: queryKeys.extensionGrants(companyId, employeeId), queryFn: () => extensionsApi.grants(companyId, employeeId) });
export const useAutomations = () => useQuery({ queryKey: queryKeys.automationList, queryFn: () => automationsApi.list(null) });
export const useAutomationTemplates = () => useQuery({ queryKey: queryKeys.automationTemplates, queryFn: automationsApi.templates });
export const useAutomationRuns = (workflowId: string | null) => useQuery({ queryKey: queryKeys.automationRuns(workflowId), queryFn: () => automationsApi.runs(workflowId, 50) });
export const useAutomationRun = (runId: string | null) => useQuery({ queryKey: queryKeys.automationRun(runId ?? ""), queryFn: () => automationsApi.run(runId as string), enabled: !!runId });
export const useAutomationHealth = () => useQuery({ queryKey: queryKeys.automationHealth, queryFn: () => automationsApi.healthSummary(null) });
export const useAutomationApprovals = () => useQuery({ queryKey: queryKeys.automationApprovals, queryFn: automationsApi.approvals });
export const useEmployeeLessons = (id: string) => useQuery({ queryKey: queryKeys.employeeLessons(id), queryFn: () => learningApi.lessons(id) });
export const useEmployeeMemory = (id: string) => useQuery({ queryKey: queryKeys.employeeMemory(id), queryFn: () => learningApi.memory(id) });
export const useEmployeeReviewStats = (id: string) => useQuery({ queryKey: queryKeys.employeeReviewStats(id), queryFn: () => learningApi.reviewStats(id) });

export const useTasks = (filter: TaskFilter, enabled = true) => useQuery({ queryKey: queryKeys.taskList(filter), queryFn: () => api.tasksList(filter), enabled });
export const useBoard = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskBoard(companyId ?? ""), queryFn: () => api.taskBoard(companyId as string), enabled: !!companyId });
export const useTask = (id: string | null) => useQuery({ queryKey: queryKeys.taskDetail(id ?? ""), queryFn: () => api.taskGet(id as string), enabled: !!id });
export const useWorkOverlaps = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskOverlaps(companyId ?? ""), queryFn: () => api.workOverlaps(companyId as string), enabled: !!companyId });
export const useWorkReviewWaits = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskReviewWaits(companyId ?? ""), queryFn: () => api.workReviewWaits(companyId as string), enabled: !!companyId });
export const useAssignmentProposals = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.taskProposals(companyId ?? ""), queryFn: () => api.assignmentProposals(companyId as string, 10), enabled: !!companyId });

export const useProjects = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.projectList(companyId ?? ""), queryFn: () => projectsApi.projectsList(companyId as string), enabled: !!companyId });
export const useProject = (id: string | null) =>
  useQuery({ queryKey: queryKeys.projectDetail(id ?? ""), queryFn: () => projectsApi.projectGet(id as string), enabled: !!id });

export const useWorkCounts = () => useQuery({ queryKey: queryKeys.workCounts, queryFn: api.workCounts });
export const useBriefing = () => useQuery({ queryKey: queryKeys.briefing, queryFn: api.briefing });
export const useCompanyWorkState = (companyId: string) => useQuery({ queryKey: queryKeys.companyWork(companyId), queryFn: () => teamApi.companyWorkState(companyId) });
export const useTasksDoneSince = (since: string) => useQuery({ queryKey: queryKeys.tasksDoneSince(since), queryFn: () => teamApi.tasksCompletedSince(since) });
export const useAgentRuns = (companyId: string | null) => useQuery({ queryKey: queryKeys.agentRuns(companyId), queryFn: () => api.agentRuns(companyId, 20) });
export const useRun = (id: string | null) => useQuery({ queryKey: queryKeys.run(id ?? ""), queryFn: () => api.runGet(id as string), enabled: !!id });

export const useApprovalsPending = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.approvalsPending(companyId), queryFn: () => api.approvalsPending(companyId) });
export const useApprovalsDecided = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.approvalsDecided(companyId), queryFn: () => api.approvalsDecided(companyId, 20) });
export const useReviewsPending = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.reviewsPending(companyId), queryFn: () => api.reviewsPending(companyId) });
/** Everything waiting on the owner, ranked by the fixed risk score (aai-digest review_risk). */
export const useReviewInbox = (companyId: string | null = null) =>
  useQuery({ queryKey: queryKeys.reviewInbox(companyId), queryFn: () => reviewInboxApi.list(companyId) });

export const useNotifications = (enabled: boolean) => useQuery({ queryKey: queryKeys.notificationList, queryFn: () => api.notificationsList(false, 40), enabled });
export const useUnreadNotifications = () => useQuery({ queryKey: queryKeys.notificationCount, queryFn: api.notificationsUnreadCount });

export function usePlanningSessions(companyId: string) {
  return useQuery({ queryKey: queryKeys.planningSessions(companyId), queryFn: () => planningApi.sessions(companyId) });
}

export function usePlanningSession(id: string | null) {
  return useQuery({ queryKey: queryKeys.planningSession(id ?? ""), queryFn: () => planningApi.session(id ?? ""), enabled: id !== null });
}

/** The company's goals on autopilot. Work moves on its own, so it is looked at again every 15 s. */
export function useAutopilots(companyId: string) {
  return useQuery({ queryKey: queryKeys.autopilot(companyId), queryFn: () => autopilotApi.list(companyId), refetchInterval: 15_000 });
}
