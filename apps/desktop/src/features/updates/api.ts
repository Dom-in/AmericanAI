/**
 * Signed self-update (src-tauri/src/updater.rs, commands/updates.rs).
 * Same mirroring rules as `lib/api.ts`.
 */
import { Channel } from "@tauri-apps/api/core";
import { call } from "@/lib/api";

/** `updater::UpdateInfo`. */
export interface UpdateInfo {
  version: string;
  /** RFC 3339 as written in latest.json, or null. */
  date: string | null;
  notes: string | null;
}

/** `updater::UpdateStatus`. */
export interface UpdateStatus {
  current_version: string;
  configured: boolean;
  not_configured_reason: string | null;
  endpoint_hosts: string[];
  /** False in development builds: they can check but never install. */
  can_install: boolean;
  available: UpdateInfo | null;
  downloaded: boolean;
}

/** `updater::CheckResult`. */
export interface CheckResult {
  current_version: string;
  update: UpdateInfo | null;
  /** That update was downloaded before this check and is still ready to install. */
  downloaded: boolean;
}

/** `updater::DownloadOutcome` (internally tagged by `status`). */
export type DownloadOutcome =
  | { status: "ready"; version: string; size_bytes: number }
  | { status: "signature_rejected"; version: string; detail: string };

/** `updater::DownloadProgress`. */
export interface DownloadProgress {
  downloaded_bytes: number;
  total_bytes: number | null;
}

export const updatesApi = {
  status: () => call<UpdateStatus>("update_status"),
  check: () => call<CheckResult>("update_check"),
  download: (onProgress: (p: DownloadProgress) => void) => {
    const channel = new Channel<DownloadProgress>();
    channel.onmessage = onProgress;
    return call<DownloadOutcome>("update_download", { onProgress: channel });
  },
  /**
   * Checks once more that the release still offers this package, then closes the app and runs the
   * verified installer; resolves only if that failed to start. `withoutCheck` counts only after
   * `update.recheck_failed`.
   */
  install: (withoutCheck: boolean) => call<null>("update_install", { withoutCheck }),
};

export const UPDATE_STATUS_KEY = ["updates", "status"] as const;
