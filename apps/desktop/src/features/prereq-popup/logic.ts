/**
 * Pure logic for the missing-prerequisite popup: which tool is shown next,
 * when a dismissed one comes back, how install status updates are accepted,
 * and the words shown for each state. No React, no adapter calls.
 */
import { t } from "@/lib/i18n";
import type { Assignee, AssigneeOption, InstallRequest, InstallState, InstallStatus, MissingPrereq } from "./types";

// ---- Dismissal ---------------------------------------------------------------

/** "Remind me later" hides a tool for this long. */
export const REMIND_LATER_HOURS = 24;

const HOUR_MS = 60 * 60 * 1000;

/** Milliseconds since the epoch, or null when the value is missing or not a date. */
export function parseTime(iso: string | null | undefined): number | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  return Number.isNaN(t) ? null : t;
}

/** The `until` sent with "Remind me later". */
export function remindLaterUntil(now: number, hours: number = REMIND_LATER_HOURS): string {
  return new Date(now + hours * HOUR_MS).toISOString();
}

/**
 * Hidden by "Remind me later": the later of the backend's `dismissed_until`
 * and the one recorded locally (before the backend list catches up) is still
 * in the future. A value that is not a date hides nothing, so a bad record
 * can never silence a tool for good.
 */
export function isDismissed(prereq: MissingPrereq, localUntil: string | undefined, now: number): boolean {
  const times = [parseTime(prereq.dismissed_until), parseTime(localUntil)].filter((t): t is number => t !== null);
  return times.some((t) => t > now);
}

// ---- Queue -------------------------------------------------------------------

export interface QueueFilter {
  /** Closed with Cancel in this session. They come back after the app restarts. */
  closed: ReadonlySet<string>;
  /** Local "Remind me later" times, by prerequisite id. */
  dismissed: Readonly<Record<string, string>>;
  now: number;
}

/**
 * Tools still to offer, in the backend's order (most needed first). Duplicate
 * ids keep their first entry.
 */
export function visibleQueue(missing: readonly MissingPrereq[], filter: QueueFilter): MissingPrereq[] {
  const seen = new Set<string>();
  return missing.filter((p) => {
    if (seen.has(p.id)) return false;
    seen.add(p.id);
    return !filter.closed.has(p.id) && !isDismissed(p, filter.dismissed[p.id], filter.now);
  });
}

// ---- Phases ------------------------------------------------------------------

export type Phase =
  /** "You're missing Rust", with Download and Cancel. */
  | { kind: "ask" }
  /** Pick who installs it and whether the licence is accepted. */
  | { kind: "choose"; error: string | null }
  /** requestInstall is in flight. */
  | { kind: "sending" }
  /** The backend accepted the request; status comes from installStatus. */
  | { kind: "tracking"; request: InstallRequest; status: InstallStatus | null; pollErrors: number };

/** The tool the owner is dealing with, held even after the backend stops listing it (it was installed). */
export interface Active {
  prereq: MissingPrereq;
  phase: Phase;
}

export interface CurrentView {
  prereq: MissingPrereq;
  phase: Phase;
  /** 1-based place in the queue; always 1, the shown one is first. */
  position: number;
  total: number;
}

/**
 * One dialog at a time: the active tool if there is one, otherwise the head
 * of the queue. Null when there is nothing to show.
 */
export function currentView(active: Active | null, queue: readonly MissingPrereq[]): CurrentView | null {
  if (active) {
    const others = queue.filter((p) => p.id !== active.prereq.id).length;
    return { prereq: active.prereq, phase: active.phase, position: 1, total: others + 1 };
  }
  const head = queue[0];
  return head ? { prereq: head, phase: { kind: "ask" }, position: 1, total: queue.length } : null;
}

export function isTerminal(state: InstallState): boolean {
  return state === "installed" || state === "failed";
}

/** Running in the background: closing the dialog only hides it. */
export function isInFlight(phase: Phase): boolean {
  return phase.kind === "sending" || (phase.kind === "tracking" && !(phase.status && isTerminal(phase.status.state)));
}

/** "Remind me later" is offered only before anything was requested. */
export function canRemindLater(phase: Phase): boolean {
  return phase.kind === "ask" || phase.kind === "choose";
}

/** Label of the dismissing button (also what Esc does). */
export function closeLabel(phase: Phase): "Cancel" | "Hide" | "Close" {
  if (phase.kind === "ask" || phase.kind === "choose") return "Cancel";
  return isInFlight(phase) ? "Hide" : "Close";
}

const STATE_RANK: Record<InstallState, number> = { waiting: 0, installing: 1, installed: 2, failed: 2 };

/**
 * Accept a status update only if it is for this request, does not go
 * backwards (installing never returns to waiting), does not replace a final
 * state, and is not older than the one shown. Returns the status to show.
 */
export function applyStatus(current: InstallStatus | null, incoming: InstallStatus, requestId: string): InstallStatus | null {
  if (incoming.request_id !== requestId) return current;
  if (!current) return incoming;
  if (isTerminal(current.state)) return current;
  if (STATE_RANK[incoming.state] < STATE_RANK[current.state]) return current;
  const a = parseTime(current.updated_at);
  const b = parseTime(incoming.updated_at);
  if (a !== null && b !== null && b < a) return current;
  return incoming;
}

/** Delay before the next status poll: the base, doubled after each failed poll, at most 30 s. */
export function pollDelay(pollErrors: number, baseMs: number): number {
  return Math.min(baseMs * 2 ** Math.max(0, pollErrors), 30_000);
}

// ---- Assignees ---------------------------------------------------------------

/** `<select>` value of an assignee. */
export function assigneeValue(a: Assignee): string {
  return a.kind === "boss" ? "boss" : `employee:${a.employee_id}`;
}

export function assigneeFromValue(value: string): Assignee {
  return value.startsWith("employee:") ? { kind: "employee", employee_id: value.slice("employee:".length) } : { kind: "boss" };
}

/** The boss, if the list names one. */
export function bossOf(options: readonly AssigneeOption[]): AssigneeOption | null {
  return options.find((o) => o.is_boss) ?? null;
}

/** Employees for the list below the default entry: everyone but the boss. */
export function listedEmployees(options: readonly AssigneeOption[]): AssigneeOption[] {
  return options.filter((o) => !o.is_boss);
}

export function bossEntryLabel(options: readonly AssigneeOption[]): string {
  const boss = bossOf(options);
  return boss ? t("prereqPopup.bossDefaultNamed", { name: boss.name }) : t("prereqPopup.bossDefault");
}

export function employeeEntryLabel(o: AssigneeOption): string {
  const params = { name: o.name, role: o.role_label };
  if (o.can_install) return t("prereqPopup.employeeEntry", params);
  return o.reason ? t("prereqPopup.employeeCannotInstallReason", { ...params, reason: o.reason }) : t("prereqPopup.employeeCannotInstall", params);
}

/** Who was asked, in a sentence ("Ada", "the company boss"). */
export function assigneeName(a: Assignee, options: readonly AssigneeOption[]): string {
  if (a.kind === "boss") return bossOf(options)?.name ?? t("prereqPopup.theBoss");
  return options.find((o) => o.employee_id === a.employee_id)?.name ?? t("prereqPopup.theEmployee");
}

/** Null when the request may be sent; otherwise why not. */
export function confirmBlocker(a: Assignee, options: readonly AssigneeOption[]): string | null {
  if (a.kind === "boss") return null;
  const o = options.find((x) => x.employee_id === a.employee_id);
  if (!o) return t("prereqPopup.chooseWho");
  if (!o.can_install) return o.reason ? t("prereqPopup.cannotInstallReason", { name: o.name, reason: o.reason }) : t("prereqPopup.cannotInstall", { name: o.name });
  return null;
}

// ---- Words -------------------------------------------------------------------

export type StatusTone = "neutral" | "accent" | "ok" | "danger";

export interface StatusView {
  tone: StatusTone;
  /** Short state word next to the dot. */
  label: string;
  /** One sentence. Says "installed" only when the backend reported it. */
  text: string;
}

/**
 * Words for the current status. `who` is the asked employee's name; the
 * backend's `assignee_name` wins once it reports one (the boss may hand on).
 */
export function statusView(status: InstallStatus | null, prereqName: string, who: string): StatusView {
  if (!status) return { tone: "neutral", label: t("prereqPopup.stateRequested"), text: t("prereqPopup.requestSent", { who }) };
  const name = status.assignee_name || who;
  switch (status.state) {
    case "waiting":
      return { tone: "neutral", label: t("prereqPopup.stateWaiting"), text: t("prereqPopup.waitingFor", { name }) };
    case "installing":
      return { tone: "accent", label: t("prereqPopup.stateInstalling"), text: t("prereqPopup.isInstalling", { name, tool: prereqName }) };
    case "installed":
      return {
        tone: "ok",
        label: t("prereqPopup.stateInstalled"),
        text: status.version ? t("prereqPopup.installedVersion", { tool: prereqName, version: status.version }) : t("prereqPopup.installedNoVersion", { tool: prereqName }),
      };
    case "failed":
      return { tone: "danger", label: t("prereqPopup.stateFailed"), text: t("prereqPopup.notInstalledReason", { tool: prereqName, reason: status.error || t("prereqPopup.noReason") }) };
  }
}

export function dialogTitle(prereq: MissingPrereq, phase: Phase): string {
  const tool = prereq.name;
  if (phase.kind === "tracking" && phase.status?.state === "installed") return t("prereqPopup.titleInstalled", { tool });
  if (phase.kind === "tracking" && phase.status?.state === "failed") return t("prereqPopup.titleFailed", { tool });
  if (phase.kind === "tracking" || phase.kind === "sending") return t("prereqPopup.titleInstalling", { tool });
  return t("prereqPopup.titleMissing", { tool });
}

/** What the owner can do about it, given what this computer has. */
export type InstallRoute = "winget" | "download_page" | "none";

export function installRoute(prereq: MissingPrereq): InstallRoute {
  if (prereq.winget_available) return "winget";
  return prereq.fallback_url ? "download_page" : "none";
}

/**
 * The flags `InstallRecipe::argv` adds when the owner accepts the licence
 * terms (crates/aai-projectkit/src/install/recipes.rs).
 */
export const LICENCE_FLAGS = ["--accept-package-agreements", "--accept-source-agreements"] as const;

/**
 * The exact command that will run. With the licence ticked the backend runs
 * (and binds the pre-approval to) a longer command than `command`, so the
 * dialog must show that one: the backend's `command_with_licence` when it
 * sends it, else `command` plus the recipe's licence flags.
 */
export function commandFor(prereq: Pick<MissingPrereq, "command" | "command_with_licence">, acceptLicence: boolean): string {
  if (!acceptLicence) return prereq.command;
  if (prereq.command_with_licence) return prereq.command_with_licence;
  const missing = LICENCE_FLAGS.filter((f) => !prereq.command.split(/\s+/).includes(f));
  return missing.length ? `${prereq.command} ${missing.join(" ")}` : prereq.command;
}

// ---- Focus trap --------------------------------------------------------------

/**
 * Index to focus after Tab (or Shift+Tab) inside the dialog, wrapping at the
 * ends. `current` is -1 when focus is not on one of the `count` elements.
 */
export function nextFocusIndex(count: number, current: number, backwards: boolean): number {
  if (count <= 0) return -1;
  if (current < 0) return backwards ? count - 1 : 0;
  return backwards ? (current - 1 + count) % count : (current + 1) % count;
}

/** Said when status polls keep failing; shown under the status and announced. */
export const pollErrorText = (): string => t("prereqPopup.pollError");
/** The English of `pollErrorText`, for tests. */
export const POLL_ERROR_TEXT = "Could not get the latest status. Trying again.";

/** The words for `closeLabel`. */
export function closeLabelText(label: ReturnType<typeof closeLabel>): string {
  return t(label === "Cancel" ? "prereqPopup.closeCancel" : label === "Hide" ? "prereqPopup.closeHide" : "prereqPopup.closeClose");
}

/**
 * The text of the dialog's one persistent live region. The region exists for the whole
 * dialog and only its text changes, so screen readers announce each step (a region that
 * mounts together with its text is often not read). The page behind the modal is inert,
 * so the app shell's announcer cannot be used here.
 */
export function liveMessage(phase: Phase, view: StatusView | null, who: string, notice: string | null | undefined): string {
  if (phase.kind === "sending") return t("prereqPopup.sendingTo", { who });
  if (phase.kind === "tracking" && view) {
    const terminal = phase.status !== null && isTerminal(phase.status.state);
    const pollProblem = !terminal && phase.pollErrors > 0 ? ` ${pollErrorText()}` : "";
    return `${t("prereqPopup.liveStatus", { label: view.label, text: view.text })}${pollProblem}`;
  }
  return notice ?? "";
}
