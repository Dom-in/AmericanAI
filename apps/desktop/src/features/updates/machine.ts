/**
 * The update flow as one pure state machine, shared by the top banner, the
 * status-bar version control and Settings > Updates.
 *
 * Rules it enforces:
 * - Nothing is ever installed by this machine; installing is a separate,
 *   confirmed action (see RestartDialog).
 * - With automatic checks off, an update found by nobody's request shows no
 *   banner. A check or download the owner started always shows its outcome.
 * - A signature failure ends in `rejected`; the only way on is a fresh check.
 */
import type { CheckResult, DownloadOutcome, DownloadProgress, UpdateInfo, UpdateStatus } from "./api";

/** How long "Later" hides the banner for one version (also until the next start: this state is not stored). */
export const DISMISS_MS = 24 * 60 * 60 * 1000;
/** Background check interval while the app is open and checks are on. */
export const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

export type FailedStage = "check" | "download" | "install";

export interface UpdateFailure {
  stage: FailedStage;
  /** Already translated for the owner. */
  message: string;
  code: string | null;
}

export type Phase =
  | { kind: "idle" }
  | { kind: "available"; update: UpdateInfo }
  | { kind: "downloading"; update: UpdateInfo; progress: DownloadProgress | null }
  /** Downloaded and signature-verified; restarting installs it. */
  | { kind: "ready"; update: UpdateInfo }
  | { kind: "installing"; update: UpdateInfo }
  /** The package did not match the signing key; it was discarded. */
  | { kind: "rejected"; update: UpdateInfo; detail: string }
  | { kind: "failed"; update: UpdateInfo | null; failure: UpdateFailure };

export interface UpdateState {
  phase: Phase;
  configured: boolean;
  currentVersion: string | null;
  canInstall: boolean;
  /** Settings > Updates: "Check for updates when AmericanAI starts". */
  checksOn: boolean;
  /** A check runs now. Kept apart from `phase` so a background check never hides a known update. */
  checking: boolean;
  /** The owner checked or downloaded this session, so what was found may be shown even with checks off. */
  ownerAsked: boolean;
  /** "Later" for one version, until this time (ms). */
  dismissed: { version: string; until: number } | null;
  /** The last check the owner started found nothing newer (ms). */
  upToDateAt: number | null;
  /** The owner chose to restart once the work in progress has finished. */
  waitingForWork: boolean;
  restartOpen: boolean;
}

export const initialUpdateState: UpdateState = {
  phase: { kind: "idle" },
  configured: false,
  currentVersion: null,
  canInstall: false,
  checksOn: false,
  checking: false,
  ownerAsked: false,
  dismissed: null,
  upToDateAt: null,
  waitingForWork: false,
  restartOpen: false,
};

export type UpdateEvent =
  | { type: "status"; status: UpdateStatus }
  | { type: "checksOn"; on: boolean }
  | { type: "checkStarted"; ownerAsked: boolean }
  | { type: "checkFinished"; result: CheckResult; ownerAsked: boolean; now: number }
  | { type: "checkFailed"; ownerAsked: boolean; message: string; code: string | null }
  | { type: "downloadStarted" }
  | { type: "progress"; progress: DownloadProgress }
  | { type: "downloadFinished"; outcome: DownloadOutcome }
  | { type: "downloadFailed"; message: string; code: string | null }
  | { type: "installStarted" }
  | { type: "installFailed"; message: string; code: string | null }
  | { type: "dismiss"; now: number }
  | { type: "clearFailure" }
  | { type: "waitForWork"; on: boolean }
  | { type: "restartDialog"; open: boolean };

/** The update the phase is about, if any. */
export function updateOf(phase: Phase): UpdateInfo | null {
  return phase.kind === "idle" ? null : phase.update;
}

const busy = (phase: Phase) => phase.kind === "downloading" || phase.kind === "installing";

export function reduceUpdate(state: UpdateState, event: UpdateEvent): UpdateState {
  const { phase } = state;
  switch (event.type) {
    case "status": {
      const s = event.status;
      const next = { ...state, configured: s.configured, currentVersion: s.current_version, canInstall: s.can_install };
      if (busy(phase)) return next;
      if (!s.available) {
        // A later check found nothing (or the build is not configured); failures stay until dismissed.
        return phase.kind === "available" || phase.kind === "ready" ? { ...next, phase: { kind: "idle" } } : next;
      }
      if (s.downloaded) return { ...next, phase: { kind: "ready", update: s.available } };
      if ((phase.kind === "rejected" || phase.kind === "failed") && updateOf(phase)?.version === s.available.version) return next;
      return { ...next, phase: { kind: "available", update: s.available } };
    }
    case "checksOn":
      return { ...state, checksOn: event.on };
    case "checkStarted":
      return { ...state, checking: true, ownerAsked: state.ownerAsked || event.ownerAsked };
    case "checkFinished": {
      const found = event.result.update;
      const next = { ...state, checking: false, currentVersion: event.result.current_version, upToDateAt: event.ownerAsked && !found ? event.now : state.upToDateAt };
      if (busy(phase)) return next;
      if (!found) return { ...next, phase: { kind: "idle" } };
      // The backend keeps an earlier download only when the release still offers exactly that package.
      if (event.result.downloaded) return { ...next, phase: { kind: "ready", update: found }, upToDateAt: null };
      return { ...next, phase: { kind: "available", update: found }, upToDateAt: null, waitingForWork: false, restartOpen: false };
    }
    case "checkFailed": {
      const next = { ...state, checking: false };
      // A background check that fails keeps whatever was known; only the owner's own check reports.
      if (!event.ownerAsked || busy(phase)) return next;
      return { ...next, phase: { kind: "failed", update: updateOf(phase), failure: { stage: "check", message: event.message, code: event.code } } };
    }
    case "downloadStarted": {
      const update = updateOf(phase);
      if (!update || busy(phase)) return state;
      return { ...state, ownerAsked: true, phase: { kind: "downloading", update, progress: null } };
    }
    case "progress":
      return phase.kind === "downloading" ? { ...state, phase: { ...phase, progress: event.progress } } : state;
    case "downloadFinished": {
      if (phase.kind !== "downloading") return state;
      const o = event.outcome;
      if (o.status === "signature_rejected") return { ...state, restartOpen: false, phase: { kind: "rejected", update: phase.update, detail: o.detail } };
      // The owner asked to update: the restart question comes straight after the download.
      return { ...state, restartOpen: true, phase: { kind: "ready", update: phase.update } };
    }
    case "downloadFailed":
      if (phase.kind !== "downloading") return state;
      return { ...state, phase: { kind: "failed", update: phase.update, failure: { stage: "download", message: event.message, code: event.code } } };
    case "installStarted":
      if (phase.kind !== "ready") return state;
      return { ...state, waitingForWork: false, phase: { kind: "installing", update: phase.update } };
    case "installFailed":
      if (phase.kind !== "installing") return state;
      return { ...state, restartOpen: false, phase: { kind: "failed", update: phase.update, failure: { stage: "install", message: event.message, code: event.code } } };
    case "dismiss": {
      const update = updateOf(phase);
      if (!update) return state;
      return { ...state, waitingForWork: false, dismissed: { version: update.version, until: event.now + DISMISS_MS } };
    }
    case "clearFailure":
      if (phase.kind === "rejected") return { ...state, phase: { kind: "idle" } };
      if (phase.kind === "failed") {
        if (!phase.update) return { ...state, phase: { kind: "idle" } };
        // A failed install keeps its verified download; anything else goes back to "available".
        return { ...state, phase: { kind: phase.failure.stage === "install" ? "ready" : "available", update: phase.update } };
      }
      return state;
    case "waitForWork":
      return { ...state, waitingForWork: event.on, restartOpen: false };
    case "restartDialog":
      return { ...state, restartOpen: event.open && phase.kind === "ready" };
  }
}

/** What the top banner shows, or null for no banner. */
export function bannerPhase(state: UpdateState, now: number): Phase | null {
  const { phase } = state;
  const update = updateOf(phase);
  if (!update) return null;
  const hidden = state.dismissed?.version === update.version && state.dismissed.until > now;
  switch (phase.kind) {
    case "available":
      // Nobody asked and checks are off: no banner.
      return (state.checksOn || state.ownerAsked) && !hidden ? phase : null;
    case "ready":
      return hidden ? null : phase;
    case "downloading":
    case "installing":
    case "rejected":
      return phase;
    case "failed":
      return hidden ? null : phase;
    case "idle":
      return null;
  }
}

/** What the status-bar version control reads. */
export type VersionMode = "plain" | "update" | "downloading" | "ready" | "installing";

export function versionMode(state: UpdateState): VersionMode {
  switch (state.phase.kind) {
    case "available":
      return "update";
    case "downloading":
      return "downloading";
    case "ready":
      return "ready";
    case "installing":
      return "installing";
    default:
      return "plain";
  }
}
