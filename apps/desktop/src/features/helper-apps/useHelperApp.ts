import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { hasBackend } from "@/lib/api";
import { helperAppsApi, type HelperApp, type HelperAppId, type HelperJob } from "@/lib/api-helper-apps";
import { updatable, updateAll, type UpdateAllState } from "./logic";

export const HELPER_APPS_KEY = ["helper-apps"] as const;
const UPDATE_ALL_KEY = ["helper-apps-update-all"] as const;
const NOT_UPDATING: UpdateAllState = { active: false, waiting: [], errors: {} };
const jobKey = (id: HelperAppId) => ["helper-app-job", id] as const;
const JOB_POLL_MS = 1000;
const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

export const isRunning = (job: HelperJob | null | undefined): job is HelperJob => job?.state === "running" || job?.state === "checking";

/** Every helper app as it is on this computer. `look: false` only reads what another part of the app already loaded. */
export function useHelperApps(look = true) {
  return useQuery({ queryKey: HELPER_APPS_KEY, queryFn: helperAppsApi.list, enabled: look && hasBackend() });
}

/** Asks which versions are published, on a click. */
export function useCheckHelperApps() {
  const client = useQueryClient();
  return useMutation({ mutationFn: helperAppsApi.check, onSuccess: (apps) => client.setQueryData(HELPER_APPS_KEY, apps) });
}

/** The same check by itself, at start and about every 6 hours, only while the owner has automatic update checks on. */
export function useAutoCheckHelperApps(on: boolean): void {
  const client = useQueryClient();
  useQuery({
    queryKey: ["helper-apps-auto-check"],
    queryFn: async () => {
      client.setQueryData(HELPER_APPS_KEY, await helperAppsApi.check());
      return Date.now();
    },
    enabled: on && hasBackend(),
    staleTime: CHECK_INTERVAL_MS,
    refetchInterval: CHECK_INTERVAL_MS,
    refetchOnWindowFocus: false,
    retry: false,
  });
}

function keepJob(client: QueryClient, job: HelperJob): void {
  client.setQueryData(jobKey(job.app_id), job);
  client.setQueryData<HelperApp[]>(HELPER_APPS_KEY, (apps) => apps?.map((a) => (a.id === job.app_id ? { ...a, job } : a)));
}

/** Starts one update and waits for its end. A missed look at it is tried again; the job itself goes on. */
async function runToEnd(client: QueryClient, app: HelperApp): Promise<HelperJob> {
  if (!app.offer) throw new Error("nothing to update");
  let job = await helperAppsApi.start(app.id, app.offer);
  keepJob(client, job);
  let missed = 0;
  while (isRunning(job)) {
    await new Promise((done) => setTimeout(done, JOB_POLL_MS));
    try {
      const now = await helperAppsApi.job(app.id);
      if (!now || now.id !== job.id) throw new Error("the update is no longer known");
      job = now;
      missed = 0;
    } catch (e) {
      if (++missed >= 5) throw e;
    }
  }
  keepJob(client, job);
  // The version and the next offer.
  await client.invalidateQueries({ queryKey: HELPER_APPS_KEY });
  return job;
}

/** "Update all", on a click. It goes on when the owner opens another page. */
export function useUpdateAll() {
  const client = useQueryClient();
  const state = useQuery({ queryKey: UPDATE_ALL_KEY, queryFn: () => NOT_UPDATING, initialData: NOT_UPDATING, enabled: false, gcTime: Infinity }).data;
  const start = (apps: readonly HelperApp[]) => {
    if (client.getQueryData<UpdateAllState>(UPDATE_ALL_KEY)?.active) return;
    void updateAll(
      updatable(apps),
      (app) => runToEnd(client, app),
      (s) => client.setQueryData(UPDATE_ALL_KEY, s),
    );
  };
  return { state, start };
}

/** The latest job of one app, followed while it runs, and the clicks that start and stop it. */
export function useHelperJob(app: HelperApp | undefined) {
  const client = useQueryClient();
  const id = app?.id;
  const running = isRunning(app?.job);
  const poll = useQuery({
    queryKey: jobKey(id ?? "git"),
    queryFn: () => helperAppsApi.job(id ?? "git"),
    enabled: running && !!id,
    refetchInterval: running ? JOB_POLL_MS : false,
  });
  const polled = poll.data;
  useEffect(() => {
    if (!running || !polled || polled.id !== app?.job?.id || polled.state === app.job.state) return;
    keepJob(client, polled);
    // It ended: look at the computer again for the version and the next offer.
    if (!isRunning(polled)) void client.invalidateQueries({ queryKey: HELPER_APPS_KEY });
  }, [client, running, polled, app?.job]);

  const start = useMutation({
    mutationFn: () => {
      if (!app?.offer) throw new Error("nothing to install");
      return helperAppsApi.start(app.id, app.offer);
    },
    onSuccess: (job) => keepJob(client, job),
    // What was offered is out of date: show what is true now.
    onError: () => void client.invalidateQueries({ queryKey: HELPER_APPS_KEY }),
  });
  const cancel = useMutation({ mutationFn: (jobId: string) => helperAppsApi.cancel(jobId) });
  return { start, cancel, pollError: running ? poll.error : null };
}
