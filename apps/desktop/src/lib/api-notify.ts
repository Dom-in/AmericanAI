/**
 * Desktop notification preferences (aai-notify prefs.rs, kind.rs; src-tauri
 * commands/notify.rs). Toasts are raised by the backend; stored preferences
 * that no longer parse come back as an error, and `set(null)` resets them.
 * Same mirroring rules as `api.ts`.
 */
import { call } from "./api";

/** `NotifyKind`, in `NotifyKind::ALL` order, grouped as `KindClass` groups them. */
export const NOTIFY_KIND_GROUPS = {
  waiting_on_you: ["tool_approval", "automation_approval", "question", "plan_decision", "review", "assistant_proposal", "inbox_message"],
  problem: ["run_failed", "run_blocked", "run_stalled", "task_failed", "task_blocked", "budget_incident", "missing_tool", "usage_limit", "account_problem"],
  critical: ["emergency_stop", "all_accounts_auth_failed"],
  info: ["task_completed", "milestone_reached"],
} as const;
export type NotifyGroup = keyof typeof NOTIFY_KIND_GROUPS;
export type NotifyKind = (typeof NOTIFY_KIND_GROUPS)[NotifyGroup][number];
/** `NotifyKind::is_approval`: what "still tell me about approvals" lets through quiet hours. */
export const APPROVAL_KINDS = ["tool_approval", "automation_approval", "plan_decision"] as const satisfies readonly NotifyKind[];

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
/** `FocusMode`: which items toast at once and which wait for a digest. */
export const FOCUS_MODES = ["off", "decisions_only", "digest"] as const;
export type FocusMode = (typeof FOCUS_MODES)[number];
/** `DIGEST_INTERVALS`, minutes. */
export const DIGEST_INTERVALS = [15, 30, 60] as const;
/** Reminder waits offered in the settings (the backend takes 1 to 72 hours). */
export const REMIND_HOURS = [1, 2, 4, 8, 12, 24] as const;

export interface NotifyPrefs {
  enabled: boolean;
  /** Kinds missing here use the backend's defaults. */
  kinds: Partial<Record<NotifyKind, KindPrefs>>;
  quiet_hours: QuietHours | null;
  critical_bypasses_quiet_hours: boolean;
  /** Approvals (`NotifyKind::is_approval`) still notify during quiet hours. Off by default. */
  approvals_bypass_quiet_hours: boolean;
  suppress_when_focused: boolean;
  focus: FocusMode;
  digest_every_mins: number;
  /** Hours a decision waits before a reminder; `null` turns reminders off. */
  remind_after_hours: number | null;
  /** A sound with notifications that need the owner or tell of a failure; never in quiet hours. */
  sound: boolean;
}

/** `DigestStatus`: what the next digest holds. `parts` is `[kind, count]` pairs. */
export interface DigestStatus {
  mode: FocusMode;
  every_mins: number;
  pending: number;
  parts: [string, number][];
  /** RFC 3339; null when nothing waits. Quiet hours may push it later. */
  due: string | null;
}

export const notifyApi = {
  get: () => call<NotifyPrefs>("notify_prefs_get"),
  /** `null` resets to the backend's defaults. */
  set: (prefs: NotifyPrefs | null) => call<NotifyPrefs>("notify_prefs_set", { prefs }),
  /** The screen now open (aai-notify `Screen` name); an unknown name clears it. */
  focus: (screen: string, id: string | null) => call<unknown>("notify_focus", { screen, id }),
  digestStatus: () => call<DigestStatus>("notify_digest_status"),
  /** Sends the waiting digest now; false when nothing was waiting. */
  digestNow: () => call<boolean>("notify_digest_now"),
  /** Shows one test notification under the saved settings; true when it was sent with a sound. */
  test: (title: string, body: string) => call<boolean>("notify_test", { title, body }),
};
