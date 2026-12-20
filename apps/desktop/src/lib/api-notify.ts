/**
 * Desktop notification preferences (aai-notify prefs.rs, kind.rs; src-tauri
 * commands/notify.rs). Toasts are raised by the backend; stored preferences
 * that no longer parse come back as an error, and `set(null)` resets them.
 * Same mirroring rules as `api.ts`.
 */
import { call } from "./api";

/** `NotifyKind`, in `NotifyKind::ALL` order, grouped as `KindClass` groups them. */
export const NOTIFY_KIND_GROUPS = {
  waiting_on_you: ["tool_approval", "automation_approval", "plan_decision", "review", "assistant_proposal", "inbox_message"],
  problem: ["run_failed", "run_blocked", "run_stalled", "task_failed", "task_blocked", "budget_incident", "missing_tool", "usage_limit", "account_problem"],
  critical: ["emergency_stop", "all_accounts_auth_failed"],
  info: ["task_completed", "milestone_reached"],
} as const;
export type NotifyGroup = keyof typeof NOTIFY_KIND_GROUPS;
export type NotifyKind = (typeof NOTIFY_KIND_GROUPS)[NotifyGroup][number];

export interface KindPrefs {
  toast: boolean;
  max_per_hour: number;
  coalesce_secs: number;
}
/** `QuietHours`: chrono `NaiveTime`, "HH:MM:SS"; `end` may be before `start` (crosses midnight). */
export interface QuietHours {
  start: string;
  end: string;
}
export interface NotifyPrefs {
  enabled: boolean;
  /** Kinds missing here use the backend's defaults. */
  kinds: Partial<Record<NotifyKind, KindPrefs>>;
  quiet_hours: QuietHours | null;
  critical_bypasses_quiet_hours: boolean;
  suppress_when_focused: boolean;
}

export const notifyApi = {
  get: () => call<NotifyPrefs>("notify_prefs_get"),
  /** `null` resets to the backend's defaults. */
  set: (prefs: NotifyPrefs | null) => call<NotifyPrefs>("notify_prefs_set", { prefs }),
  /** The screen now open (aai-notify `Screen` name); an unknown name clears it. */
  focus: (screen: string, id: string | null) => call<unknown>("notify_focus", { screen, id }),
};
