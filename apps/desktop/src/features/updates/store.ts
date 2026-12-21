/**
 * One update flow for the whole window: the machine in `machine.ts`, held
 * here, and the calls that drive it. The banner, the status-bar version control
 * and Settings > Updates all read this, so a download started in one shows in
 * the others.
 */
import { useQuery } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { hasBackend, toAppError } from "@/lib/api";
import { t } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { usePreferenceState } from "@/lib/queries";
import { UPDATE_STATUS_KEY, updatesApi } from "./api";
import { CHECK_INTERVAL_MS, initialUpdateState, needsCheck, reduceUpdate, type UpdateEvent, type UpdateState } from "./machine";

let state: UpdateState = initialUpdateState;
const listeners = new Set<() => void>();

export function dispatchUpdate(event: UpdateEvent): void {
  const next = reduceUpdate(state, event);
  if (next === state) return;
  state = next;
  for (const l of listeners) l();
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};
export const getUpdateState = () => state;
export const useUpdateState = (): UpdateState => useSyncExternalStore(subscribe, getUpdateState);

function failure(e: unknown): { message: string; code: string | null } {
  const err = toAppError(e);
  return { message: errorText(err, t), code: err.key ?? err.code };
}

export const updateActions = {
  /** `ownerAsked`: started by a click, so its outcome is shown even with automatic checks off. */
  async check(ownerAsked: boolean): Promise<void> {
    if (state.checking) return;
    dispatchUpdate({ type: "checkStarted", ownerAsked });
    try {
      const result = await updatesApi.check();
      dispatchUpdate({ type: "checkFinished", result, ownerAsked, now: Date.now() });
    } catch (e) {
      const f = failure(e);
      if (!ownerAsked) console.warn("automatic update check failed", f.message);
      dispatchUpdate({ type: "checkFailed", ownerAsked, ...f });
    }
  },
  /** Downloads and verifies the update found by the last check. Never installs. */
  async download(): Promise<void> {
    const before = state;
    dispatchUpdate({ type: "downloadStarted" });
    if (state === before) return;
    try {
      const outcome = await updatesApi.download((progress) => dispatchUpdate({ type: "progress", progress }));
      dispatchUpdate({ type: "downloadFinished", outcome });
    } catch (e) {
      dispatchUpdate({ type: "downloadFailed", ...failure(e) });
    }
  },
  /** Runs the failed step again. When the backend no longer has the package, it checks first. */
  async retry(): Promise<void> {
    const { phase } = state;
    dispatchUpdate({ type: "clearFailure" });
    const lost = phase.kind === "failed" && needsCheck(phase.failure);
    if (phase.kind === "failed" && phase.failure.stage === "install" && !lost) return dispatchUpdate({ type: "restartDialog", open: true });
    if (phase.kind === "failed" && phase.failure.stage === "download" && !lost) return updateActions.download();
    await updateActions.check(true);
    if ((phase.kind === "rejected" || lost) && state.phase.kind === "available") await updateActions.download();
  },
  /**
   * Closes the app and runs the verified installer. Call only after the owner confirmed.
   * `withoutCheck`: they were told that the release could not be asked again, and go on.
   */
  async install(withoutCheck = false): Promise<void> {
    dispatchUpdate({ type: "installStarted" });
    try {
      await updatesApi.install(withoutCheck);
    } catch (e) {
      const f = failure(e);
      if (f.code === "update.recheck_failed") return dispatchUpdate({ type: "installUnconfirmed" });
      if (f.code === "update.withdrawn") return dispatchUpdate({ type: "installSuperseded", update: null });
      if (f.code === "update.replaced") {
        const now = await updatesApi.status().catch(() => null);
        if (now?.available) return dispatchUpdate({ type: "installSuperseded", update: now.available });
      }
      dispatchUpdate({ type: "installFailed", ...f });
    }
  },
  dismiss: () => dispatchUpdate({ type: "dismiss", now: Date.now() }),
  clearFailure: () => dispatchUpdate({ type: "clearFailure" }),
  openRestart: () => dispatchUpdate({ type: "restartDialog", open: true }),
  closeRestart: () => dispatchUpdate({ type: "restartDialog", open: false }),
  waitForWork: (on: boolean) => dispatchUpdate({ type: "waitForWork", on }),
};

/** How often the backend's update status is read again (a local call; it picks up the startup check). */
const STATUS_POLL_MS = 60_000;

/**
 * Keeps the store in step with the backend and the owner's setting. Mount once.
 * The startup check itself runs in the backend (commands/updates.rs) and only
 * when checks are on; this adds one check about every 6 hours while open.
 */
export function useUpdateSync(): void {
  const status = useQuery({ queryKey: UPDATE_STATUS_KEY, queryFn: updatesApi.status, enabled: hasBackend(), refetchInterval: STATUS_POLL_MS });
  const { preferences } = usePreferenceState();
  const checksOn = preferences.auto_check_updates === true;
  const configured = status.data?.configured === true;

  useEffect(() => {
    if (status.data) dispatchUpdate({ type: "status", status: status.data });
  }, [status.data]);
  useEffect(() => dispatchUpdate({ type: "checksOn", on: checksOn }), [checksOn]);
  useEffect(() => {
    if (!checksOn || !configured) return;
    const id = window.setInterval(() => void updateActions.check(false), CHECK_INTERVAL_MS);
    return () => window.clearInterval(id);
  }, [checksOn, configured]);
}
