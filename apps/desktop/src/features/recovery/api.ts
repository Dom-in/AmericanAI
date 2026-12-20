/** The recovery window and safe mode (src-tauri: recovery/commands.rs, commands/safe_mode.rs; aai-app: recovery). */
import { call } from "@/lib/api";
import type { BackupEntry } from "@/lib/api-backups";

export interface RecoveryOverview {
  failed_starts: number;
  reason: string | null;
  app_version: string;
  data_dir: string;
  layout_reset_asked: boolean;
}

export interface LogTail {
  file_name: string;
  text: string;
  truncated: boolean;
}

/** Only the recovery window may call these. */
export const recoveryApi = {
  overview: () => call<RecoveryOverview>("recovery_overview"),
  backups: () => call<BackupEntry[]>("recovery_backups"),
  log: () => call<LogTail | null>("recovery_log"),
  openFolder: (folder: "logs" | "data") => call<void>("recovery_open_folder", { folder }),
  start: (safe: boolean) => call<void>("recovery_start", { safe }),
  resetLayout: () => call<void>("recovery_reset_layout"),
} as const;

/** Only the app's own window may call these. */
export const safeModeApi = {
  ready: () => call<void>("startup_ready"),
  active: () => call<boolean>("safe_mode_active"),
  leave: () => call<void>("safe_mode_leave"),
} as const;
