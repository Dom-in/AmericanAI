/**
 * Missing-prerequisite popup: "You're missing Rust", what needs it, exactly
 * what would be installed and by which command, and Download or Cancel.
 * Download asks the company boss (default) or a chosen employee to install it
 * and then shows the backend's status as it arrives.
 *
 * Several missing tools are offered one dialog at a time (see README.md).
 * All data comes through the `api` prop; nothing is shown until it arrives.
 */
import { ChevronDown, ChevronRight, Download, ExternalLink, LoaderCircle, ShieldAlert, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { Button, IconButton, Status, cx } from "@/components/ui";
import { captureFocus } from "@/lib/focusReturn";
import { t as translate, useT } from "@/lib/i18n";
import {
  applyStatus,
  assigneeFromValue,
  assigneeName,
  assigneeValue,
  bossEntryLabel,
  canRemindLater,
  closeLabel,
  closeLabelText,
  commandFor,
  confirmBlocker,
  currentView,
  dialogTitle,
  employeeEntryLabel,
  installRoute,
  isInFlight,
  isTerminal,
  listedEmployees,
  liveMessage,
  nextFocusIndex,
  pollErrorText,
  pollDelay,
  remindLaterUntil,
  statusView,
  visibleQueue,
  type Active,
  type CurrentView,
} from "./logic";
import type { Assignee, AssigneeOption, MissingPrereq, PrereqApi } from "./types";
import "./prereq-popup.css";

export interface PrereqPopupProps {
  api: PrereqApi;
  /** Change it to re-read the list and the install status at once, for example on a backend event. */
  refreshKey?: number;
  /** Re-read the missing list this often, in ms. 0 reads it only on mount and on `refreshKey`. Default 5 minutes. */
  listRefreshMs?: number;
  /** Status poll interval while an install runs, in ms. Doubles after each failed poll. Default 2 s. */
  pollMs?: number;
  /** Failures that have no place in the dialog (the list could not be read, a dismissal was not saved). */
  onError?: (error: unknown) => void;
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Mount once in the app shell. Renders nothing unless a tool is missing. */
export function PrereqPopup({ api, refreshKey = 0, listRefreshMs = 5 * 60_000, pollMs = 2000, onError }: PrereqPopupProps) {
  const [missing, setMissing] = useState<{ items: MissingPrereq[]; at: number } | null>(null);
  const [closed, setClosed] = useState<ReadonlySet<string>>(() => new Set());
  const [dismissed, setDismissed] = useState<Record<string, string>>({});
  const [active, setActive] = useState<Active | null>(null);
  const [assignees, setAssignees] = useState<AssigneeOption[] | null>(null);
  const [assigneesError, setAssigneesError] = useState<unknown>(null);
  const [assignee, setAssignee] = useState<Assignee>({ kind: "boss" });
  const [acceptLicence, setAcceptLicence] = useState(false);
  const [showDetails, setShowDetails] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  /** Bumped whenever the shown tool is closed, so late answers for it are dropped. */
  const epoch = useRef(0);

  // The missing list: on mount, on refreshKey, and every listRefreshMs.
  useEffect(() => {
    let live = true;
    const load = () =>
      api.listMissingPrereqs().then(
        (items) => {
          if (live) setMissing({ items, at: Date.now() });
        },
        (error: unknown) => {
          if (live) onErrorRef.current?.(error);
        },
      );
    void load();
    const timer = listRefreshMs > 0 ? setInterval(() => void load(), listRefreshMs) : undefined;
    return () => {
      live = false;
      if (timer) clearInterval(timer);
    };
  }, [api, refreshKey, listRefreshMs]);

  // Install status while a request runs. A refreshKey change polls at once.
  const tracking = active?.phase.kind === "tracking" ? active.phase : null;
  const requestId = tracking?.request.request_id ?? null;
  const finished = tracking?.status ? isTerminal(tracking.status.state) : false;
  const pollErrors = tracking?.pollErrors ?? 0;
  const lastRefresh = useRef(refreshKey);
  const [pollTick, setPollTick] = useState(0);
  useEffect(() => {
    if (!requestId || finished) return;
    let live = true;
    const urgent = lastRefresh.current !== refreshKey;
    lastRefresh.current = refreshKey;
    const timer = setTimeout(
      () => {
        api.installStatus(requestId).then(
          (incoming) => {
            if (!live) return;
            setActive((a) => (a && a.phase.kind === "tracking" && a.phase.request.request_id === requestId ? { ...a, phase: { ...a.phase, status: applyStatus(a.phase.status, incoming, requestId), pollErrors: 0 } } : a));
            setPollTick((n) => n + 1);
          },
          () => {
            if (!live) return;
            setActive((a) => (a && a.phase.kind === "tracking" && a.phase.request.request_id === requestId ? { ...a, phase: { ...a.phase, pollErrors: a.phase.pollErrors + 1 } } : a));
            setPollTick((n) => n + 1);
          },
        );
      },
      urgent ? 0 : pollDelay(pollErrors, pollMs),
    );
    return () => {
      live = false;
      clearTimeout(timer);
    };
    // pollErrors is read through pollTick, which changes after every poll.
  }, [api, requestId, finished, pollTick, refreshKey, pollMs]);

  const loadAssignees = useCallback(
    (prereqId: string) => {
      setAssignees(null);
      setAssigneesError(null);
      api.listAssignees(prereqId).then(setAssignees, setAssigneesError);
    },
    [api],
  );

  if (!missing) return null;
  const queue = visibleQueue(missing.items, { closed, dismissed, now: Math.max(missing.at, Date.now()) });
  const view = currentView(active, queue);
  if (!view) return null;
  const prereq = view.prereq;

  const reset = () => {
    epoch.current += 1;
    setActive(null);
    setAssignee({ kind: "boss" });
    setAcceptLicence(false);
    setShowDetails(false);
    setNotice(null);
  };

  const close = () => {
    setClosed((s) => new Set(s).add(prereq.id));
    reset();
  };

  return (
    // One dialog for the whole queue: the next tool swaps its contents instead of remounting,
    // so focus stays inside and returns to where it was only when the queue is done.
    <PrereqDialog
      view={view}
      assignees={assignees}
      assigneesError={assigneesError}
      assignee={assignee}
      acceptLicence={acceptLicence}
      showDetails={showDetails}
      notice={notice}
      actions={{
        close,
        remindLater: () => {
          const until = remindLaterUntil(Date.now());
          setDismissed((d) => ({ ...d, [prereq.id]: until }));
          reset();
          api.dismissPrereq(prereq.id, until).catch((error: unknown) => onErrorRef.current?.(error));
        },
        download: () => {
          setActive({ prereq, phase: { kind: "choose", error: null } });
          loadAssignees(prereq.id);
        },
        openPage: () => {
          const mine = epoch.current;
          setNotice(null);
          api.openDownloadPage(prereq.id).then(
            () => mine === epoch.current && setNotice(translate("prereqPopup.pageOpened", { tool: prereq.name })),
            (error: unknown) => mine === epoch.current && setNotice(translate("prereqPopup.pageOpenFailed", { error: errorText(error) })),
          );
        },
        retryAssignees: () => loadAssignees(prereq.id),
        setAssignee,
        setAcceptLicence,
        confirm: () => {
          const mine = epoch.current;
          setActive({ prereq, phase: { kind: "sending" } });
          api.requestInstall(prereq.id, assignee, acceptLicence).then(
            (request) => mine === epoch.current && setActive({ prereq, phase: { kind: "tracking", request, status: null, pollErrors: 0 } }),
            (error: unknown) => mine === epoch.current && setActive({ prereq, phase: { kind: "choose", error: translate("prereqPopup.requestFailed", { error: errorText(error) }) } }),
          );
        },
        tryAgain: () => {
          setShowDetails(false);
          setActive({ prereq, phase: { kind: "choose", error: null } });
          if (!assignees) loadAssignees(prereq.id);
        },
        toggleDetails: () => setShowDetails((v) => !v),
      }}
    />
  );
}

export interface PrereqDialogActions {
  /** Cancel, Hide or Close (also Esc). */
  close(): void;
  remindLater(): void;
  download(): void;
  openPage(): void;
  retryAssignees(): void;
  setAssignee(a: Assignee): void;
  setAcceptLicence(v: boolean): void;
  confirm(): void;
  tryAgain(): void;
  toggleDetails(): void;
}

export interface PrereqDialogProps {
  view: CurrentView;
  /** Null while loading (or before Download). */
  assignees: AssigneeOption[] | null;
  assigneesError?: unknown;
  assignee: Assignee;
  acceptLicence: boolean;
  showDetails: boolean;
  /** Result of opening the download page. */
  notice?: string | null;
  actions: PrereqDialogActions;
}

const FOCUSABLE = 'button:not([disabled]), select:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** The dialog for one tool, in whichever phase it is. */
export function PrereqDialog({ view, assignees, assigneesError, assignee, acceptLicence, showDetails, notice, actions }: PrereqDialogProps) {
  const t = useT();
  const { prereq, phase } = view;
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  const titleId = `${id}-title`;
  const descId = `${id}-desc`;
  const detailsId = `${id}-details`;
  const route = installRoute(prereq);
  const dismissLabel = closeLabelText(closeLabel(phase));
  const options = assignees ?? [];
  const who = phase.kind === "tracking" ? assigneeName(phase.request.assignee, options) : assigneeName(assignee, options);
  const blocker = phase.kind === "choose" ? confirmBlocker(assignee, options) : null;

  // Open as a modal (the page behind becomes inert), and close on unmount. Focus goes
  // back to where it was before the dialog opened (or to the page heading if that is gone).
  useEffect(() => {
    const el = ref.current;
    const restoreFocus = captureFocus();
    if (el && !el.open) el.showModal();
    return () => {
      if (el?.open) el.close();
      restoreFocus();
    };
  }, []);

  // Move focus to the phase's main control whenever the tool or the phase changes.
  const focusKey = `${prereq.id}:${phase.kind}:${phase.kind === "tracking" ? (phase.status?.state ?? "none") : ""}`;
  useEffect(() => {
    const el = ref.current?.querySelector<HTMLElement>("[data-autofocus]");
    el?.focus();
  }, [focusKey]);

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Tab" || !ref.current) return;
    const items = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
    const next = nextFocusIndex(items.length, items.indexOf(document.activeElement as HTMLElement), e.shiftKey);
    if (next < 0) return;
    e.preventDefault();
    items[next]?.focus();
  };

  const status = phase.kind === "tracking" ? statusView(phase.status, prereq.name, who) : null;
  const terminal = phase.kind === "tracking" && phase.status !== null && isTerminal(phase.status.state);
  const failed = phase.kind === "tracking" && phase.status?.state === "failed";
  const installed = phase.kind === "tracking" && phase.status?.state === "installed";
  // Focus lands on Close/Hide when there is nothing else to do, so Enter and Esc both work.
  const live = liveMessage(phase, status, who, notice);
  const blockerId = `${id}-who-error`;
  const blockerText = phase.kind === "choose" ? (phase.error ?? blocker) : null;
  const closeTakesFocus = (phase.kind === "ask" && route === "none") || phase.kind === "sending" || (phase.kind === "tracking" && !failed);

  return (
    <dialog
      ref={ref}
      className="dialog pq-dialog"
      aria-labelledby={titleId}
      aria-describedby={descId}
      onCancel={(e) => {
        e.preventDefault();
        actions.close();
      }}
      onKeyDown={onKeyDown}
    >
      <div className="dialog-surface">
        <header className="dialog-head">
          <div className="pq-head">
            {view.total > 1 && (
              <p className="pq-count">
                {t("prereqPopup.missingCount", { position: view.position, total: view.total })}
              </p>
            )}
            <h2 className="dialog-title" id={titleId}>
              {dialogTitle(prereq, phase)}
            </h2>
            <p className="dialog-desc" id={descId}>
              {t("prereqPopup.neededBecause", { reason: prereq.needed_by })}
            </p>
          </div>
          {/* A distinct name from the footer's Cancel, Hide or Close button. */}
          <IconButton icon={X} label={t("prereqPopup.closeDialog")} onClick={actions.close} />
        </header>

        <div className="dialog-body pq-body">
          <div className="sr-only" role="status" aria-live="polite" aria-atomic="true">
            {live}
          </div>
          {(phase.kind === "ask" || phase.kind === "choose") && <Facts prereq={prereq} route={route} command={commandFor(prereq, phase.kind === "choose" && acceptLicence)} />}

          {phase.kind === "ask" && route === "download_page" && (
            <p className="pq-note">
              {t("prereqPopup.noWingetPage", { tool: prereq.name })}
            </p>
          )}
          {phase.kind === "ask" && route === "none" && (
            <p className="pq-note">
              {t("prereqPopup.noWingetNone", { tool: prereq.name })}
            </p>
          )}
          {notice && <p className="pq-notice">{notice}</p>}

          {phase.kind === "choose" && (
            <div className="pq-form">
              <div className="field">
                <label className="field-label" htmlFor={`${id}-who`}>
                  {t("prereqPopup.whoInstalls")}
                </label>
                <select
                  id={`${id}-who`}
                  className="select"
                  value={assigneeValue(assignee)}
                  onChange={(e) => actions.setAssignee(assigneeFromValue(e.target.value))}
                  aria-describedby={blockerText ? `${id}-who-hint ${blockerId}` : `${id}-who-hint`}
                  aria-invalid={blocker ? true : undefined}
                  data-autofocus
                >
                  <option value="boss">{bossEntryLabel(options)}</option>
                  {listedEmployees(options).length > 0 && (
                    <optgroup label={t("prereqPopup.employees")}>
                      {listedEmployees(options).map((o) => (
                        <option key={o.employee_id} value={`employee:${o.employee_id}`} disabled={!o.can_install}>
                          {employeeEntryLabel(o)}
                        </option>
                      ))}
                    </optgroup>
                  )}
                </select>
                <p className="field-hint" id={`${id}-who-hint`}>
                  {assigneesError ? (
                    <>
                      {t("prereqPopup.assigneesError", { error: errorText(assigneesError) })}{" "}
                      <button type="button" className="link-btn" onClick={actions.retryAssignees}>
                        {t("prereqPopup.tryAgain")}
                      </button>
                    </>
                  ) : assignees === null ? (
                    t("prereqPopup.loadingEmployees")
                  ) : (
                    t("prereqPopup.bossHint")
                  )}
                </p>
              </div>

              <label className="pq-check">
                <input type="checkbox" checked={acceptLicence} onChange={(e) => actions.setAcceptLicence(e.target.checked)} aria-describedby={`${id}-licence-hint`} />
                <span>{t("prereqPopup.acceptLicence")}</span>
              </label>
              <p className="field-hint pq-check-hint" id={`${id}-licence-hint`}>
                {t("prereqPopup.licenceHint", { package: prereq.package, publisher: prereq.publisher, who })}
              </p>

              <p className="pq-note pq-note-admin">
                <ShieldAlert size={14} aria-hidden />
                <span>{t("prereqPopup.adminHint", { publisher: prereq.publisher })}</span>
              </p>

              {/* Always rendered, so the polite region exists before its text. */}
              <p className="field-error" id={blockerId} aria-live="polite">
                {blockerText ?? ""}
              </p>
            </div>
          )}

          {phase.kind === "sending" && (
            <p className="pq-status">
              <LoaderCircle className="spin" size={14} aria-hidden />
              <span>{t("prereqPopup.sendingTo", { who })}</span>
            </p>
          )}

          {phase.kind === "tracking" && status && (
            <div className="pq-tracking">
              <div className={cx("pq-status", `pq-status-${status.tone}`)}>
                {!terminal && <LoaderCircle className="spin" size={14} aria-hidden />}
                <Status tone={status.tone}>{status.label}</Status>
                <span className="pq-status-text">{status.text}</span>
              </div>
              {!terminal && phase.pollErrors > 0 && <p className="pq-faint">{pollErrorText()}</p>}
              <dl className="pq-facts pq-facts-compact">
                <dt>{t("prereqPopup.command")}</dt>
                <dd>
                  <code className="mono selectable">{commandFor(prereq, phase.request.accept_licence)}</code>
                </dd>
              </dl>
              {phase.status?.state === "failed" && phase.status.details && (
                <div className="pq-details">
                  <button type="button" className="link-btn pq-details-toggle" aria-expanded={showDetails} aria-controls={detailsId} onClick={actions.toggleDetails}>
                    {showDetails ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden />}
                    {showDetails ? t("prereqPopup.hideDetails") : t("prereqPopup.showDetails")}
                  </button>
                  {showDetails && (
                    <pre className="pq-log mono selectable" id={detailsId} tabIndex={0}>
                      {phase.status.details}
                    </pre>
                  )}
                </div>
              )}
              {isInFlight(phase) && <p className="pq-faint">{t("prereqPopup.hidingKeepsRunning")}</p>}
            </div>
          )}
        </div>

        <footer className="dialog-foot">
          {canRemindLater(phase) && (
            <button type="button" className="link-btn pq-later dialog-foot-spread" onClick={actions.remindLater}>
              {t("prereqPopup.remindLater")}
            </button>
          )}
          <Button variant={installed ? "primary" : "ghost"} onClick={actions.close} data-autofocus={closeTakesFocus || undefined}>
            {dismissLabel}
          </Button>
          {phase.kind === "ask" && route === "winget" && (
            <Button variant="primary" icon={Download} onClick={actions.download} data-autofocus>
              {t("prereqPopup.download")}
            </Button>
          )}
          {phase.kind === "ask" && route === "download_page" && (
            <Button variant="primary" icon={ExternalLink} onClick={actions.openPage} data-autofocus>
              {t("prereqPopup.openDownloadPage")}
            </Button>
          )}
          {phase.kind === "choose" && (
            <Button variant="primary" onClick={actions.confirm} disabled={blocker !== null}>
              {t("prereqPopup.askToInstall", { who })}
            </Button>
          )}
          {failed && (
            <Button variant="primary" onClick={actions.tryAgain} data-autofocus>
              {t("prereqPopup.tryAgain")}
            </Button>
          )}
        </footer>
      </div>
    </dialog>
  );
}

/** What will be installed, and from where. */
function Facts({ prereq, route, command }: { prereq: CurrentView["prereq"]; route: ReturnType<typeof installRoute>; command: string }) {
  const t = useT();
  return (
    <dl className="pq-facts">
      <dt>{t("prereqPopup.package")}</dt>
      <dd className="selectable">{prereq.package}</dd>
      <dt>{t("prereqPopup.publisher")}</dt>
      <dd className="selectable">{prereq.publisher}</dd>
      {route === "winget" ? (
        <>
          <dt>{t("prereqPopup.command")}</dt>
          <dd>
            <code className="mono selectable">{command}</code>
          </dd>
        </>
      ) : prereq.fallback_url ? (
        <>
          <dt>{t("prereqPopup.downloadPage")}</dt>
          <dd className="mono selectable">{prereq.fallback_url}</dd>
        </>
      ) : null}
      <dt>{t("prereqPopup.recipeFrom")}</dt>
      <dd className="mono selectable pq-faint">{prereq.recipe_source_url}</dd>
    </dl>
  );
}
