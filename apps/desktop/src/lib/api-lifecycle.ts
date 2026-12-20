/**
 * Closing the window, the background and keeping the computer awake
 * (src-tauri src/lifecycle, commands/lifecycle.rs). Same mirroring rules as `api.ts`.
 */
import { call } from "./api";

/** `close::OnClose`: what closing does while work runs. */
export const ON_CLOSE = ["ask", "background", "stop_and_quit"] as const;
export type OnClose = (typeof ON_CLOSE)[number];

/** `lifecycle::LifecyclePrefs`. */
export interface LifecyclePrefs {
  on_close: OnClose;
  keep_awake: boolean;
}

/** `awake::AwakeState`. */
export type AwakeState = { state: "off" } | { state: "idle" } | { state: "on_battery" } | { state: "active" } | { state: "failed"; reason: string };

/** `aai_app::quit::WorkingNow`. */
export interface WorkingNow {
  employee: string | null;
  task: string;
}

/** `commands::lifecycle::LifecycleStatus`. */
export interface LifecycleStatus {
  prefs: LifecyclePrefs;
  /** Empty while the app is locked; `working_count` is always right. */
  working: WorkingNow[];
  working_count: number;
  generating: number;
  awake: AwakeState;
  background: boolean;
  locked: boolean;
}

/** `commands::lifecycle::CloseChoice`. */
export type CloseChoice = "seen" | "cancel" | "background" | "stop_and_quit" | "quit_now";

/** `lifecycle::ClosePhase`, the payload of `CLOSE_EVENT`. */
export type ClosePhase = "ask" | "stopping" | "still_working" | "stop_failed";

/** `tray::TrayTexts`. `{n}` in `working` is filled in by the backend. */
export interface TrayTexts {
  open: string;
  working: string;
  idle: string;
  pause: string;
  resume: string;
  stop: string;
  stopped: string;
  quit: string;
  stop_and_quit: string;
  pause_reason: string;
}

export const CLOSE_EVENT = "aai://close";
export const LIFECYCLE_EVENT = "aai://lifecycle";
/** Something chosen in the tray menu failed; the payload is an `ApiError`. */
export const LIFECYCLE_PROBLEM_EVENT = "aai://lifecycle-problem";
export const LIFECYCLE_KEY = ["lifecycle"] as const;

export const lifecycleApi = {
  status: () => call<LifecycleStatus>("lifecycle_status"),
  setPrefs: (prefs: LifecyclePrefs) => call<LifecycleStatus>("lifecycle_prefs_set", { prefs }),
  close: (choice: CloseChoice, remember = false) => call<null>("lifecycle_close", { choice, remember }),
  setTexts: (texts: TrayTexts) => call<null>("lifecycle_texts_set", { texts }),
};
