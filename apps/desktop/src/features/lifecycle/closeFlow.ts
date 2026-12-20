import type { CloseChoice, ClosePhase, LifecycleStatus, TrayTexts } from "@/lib/api-lifecycle";
import { t } from "@/lib/i18n";

/** Names shown before "and N more". */
export const MAX_NAMES = 4;

/** What the close dialog offers in each phase, safest first. "seen" is never offered: it is not an answer. */
export function choicesFor(phase: ClosePhase): Exclude<CloseChoice, "seen">[] {
  switch (phase) {
    case "ask":
      return ["background", "stop_and_quit", "cancel"];
    case "stopping":
      return ["cancel"];
    case "still_working":
    case "stop_failed":
      return ["stop_and_quit", "quit_now", "cancel"];
  }
}

/** Remembering is offered only with the question itself, and only to someone signed in. */
export const canRemember = (phase: ClosePhase, status: LifecycleStatus | undefined): boolean => phase === "ask" && !!status && !status.locked;

/** The choice is sent to be remembered only when the box is ticked and shown. */
export const rememberFlag = (ticked: boolean, choice: CloseChoice, phase: ClosePhase, status: LifecycleStatus | undefined): boolean =>
  ticked && canRemember(phase, status) && (choice === "background" || choice === "stop_and_quit");

export const isBusy = (s: LifecycleStatus): boolean => s.working_count + s.generating > 0;

/** The tray menu in the current language. `{n}` stays in the text for the backend. */
export function trayTexts(): TrayTexts {
  return {
    open: t("lifecycle.trayOpen"),
    working: t("lifecycle.trayWorking", { n: "{n}" }),
    idle: t("lifecycle.trayIdle"),
    pause: t("lifecycle.trayPause"),
    resume: t("lifecycle.trayResume"),
    stop: t("app.emergencyStop"),
    stopped: t("lifecycle.trayStopped"),
    quit: t("lifecycle.trayQuit"),
    stop_and_quit: t("lifecycle.stop"),
    pause_reason: t("lifecycle.trayPauseReason"),
  };
}
