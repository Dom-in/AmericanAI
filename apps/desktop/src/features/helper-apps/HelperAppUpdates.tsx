/** In the Updates part of Settings: the programs AmericanAI uses that are on this computer, and whether a newer version is published. */
import { Download, ExternalLink, RefreshCw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useLocation } from "react-router";
import { Button, ErrorState, Panel, Skeleton, Status } from "@/components/ui";
import { FOCUS_PROGRAMS } from "@/features/updates/VersionControl";
import { hasBackend, toAppError } from "@/lib/api";
import { helperAppsApi, type HelperApp, type HelperJob } from "@/lib/api-helper-apps";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { useWorkCounts } from "@/lib/queries";
import { useActiveTurnCount } from "@/lib/turns";
import { AsksWindows } from "./AsksWindows";
import { isRunning, updatable } from "./logic";
import { useCheckHelperApps, useHelperApps, useHelperJob, useUpdateAll } from "./useHelperApp";
import "./helper-apps.css";

export function HelperAppUpdates() {
  const t = useT();
  const apps = useHelperApps();
  const check = useCheckHelperApps();
  const all = useUpdateAll();
  // Said before the click; the backend looks again and refuses an update that running work would feel.
  const turns = useActiveTurnCount();
  const working = (useWorkCounts().data?.working ?? 0) + turns > 0;
  const installed = apps.data?.filter((a) => a.installed);
  const loaded = !!installed;

  const top = useRef<HTMLDivElement>(null);
  const part = (useLocation().state as { part?: string } | null)?.part;
  useEffect(() => {
    if (part !== FOCUS_PROGRAMS.part || !loaded) return;
    top.current?.scrollIntoView({ block: "start" });
    top.current?.querySelector("button")?.focus({ preventScroll: true });
  }, [part, loaded]);

  if (!hasBackend()) return null;
  const busy = all.state.active || !!installed?.some((a) => isRunning(a.job));
  const canUpdate = updatable(installed ?? []);
  return (
    <Panel title={t("helperApps.panelTitle")}>
      {apps.error && !installed ? (
        <ErrorState compact error={apps.error} title={t("helperApps.lookFailed")} onRetry={() => void apps.refetch()} />
      ) : !installed ? (
        <Skeleton lines={3} />
      ) : (
        <div className="stack" ref={top}>
          <p className="field-hint">{t("helperApps.panelHint")}</p>
          {installed.length === 0 ? (
            <p>{t("helperApps.noneInstalled")}</p>
          ) : (
            <>
              <div className="toolbar">
                <Button icon={RefreshCw} onClick={() => check.mutate()} busy={check.isPending} disabled={busy}>
                  {t("helperApps.check")}
                </Button>
                {canUpdate.length > 1 && (
                  <>
                    <Button variant="primary" icon={Download} onClick={() => all.start(installed)} disabled={busy || working || check.isPending}>
                      {t("helperApps.updateAll")}
                    </Button>
                    <span className="field-hint">{t("helperApps.updateAllHint")}</span>
                  </>
                )}
              </div>
              {working && canUpdate.length > 0 && !busy && <p role="status">{t("helperApps.workRunning")}</p>}
              <ul className="helper-app-list">
                {installed.map((a) => (
                  <Row key={a.id} app={a} blocked={busy || working || check.isPending} waiting={all.state.waiting.includes(a.id)} allError={all.state.errors[a.id]} />
                ))}
              </ul>
            </>
          )}
          {check.error && (
            <p className="field-error" role="alert">
              {errorText(toAppError(check.error), t)}
            </p>
          )}
        </div>
      )}
    </Panel>
  );
}

function Row({ app, blocked, waiting, allError }: { app: HelperApp; blocked: boolean; waiting: boolean; allError: unknown }) {
  const { start, cancel, pollError } = useHelperJob(app);
  const [pageError, setPageError] = useState<unknown>(null);
  return (
    <HelperAppRow
      app={app}
      busy={start.isPending || cancel.isPending}
      blocked={blocked}
      waiting={waiting}
      error={start.error ?? cancel.error ?? pollError ?? pageError ?? allError}
      onUpdate={() => start.mutate()}
      onCancel={(id) => cancel.mutate(id)}
      onOpenPage={() => {
        setPageError(null);
        helperAppsApi.openPage(app.id, "official").catch(setPageError);
      }}
    />
  );
}

export interface HelperAppRowProps {
  app: HelperApp;
  busy: boolean;
  /** Something else runs that an update has to wait for. */
  blocked?: boolean;
  /** Its turn in "Update all" is still to come. */
  waiting?: boolean;
  error: unknown;
  onUpdate: () => void;
  onCancel: (jobId: string) => void;
  onOpenPage: () => void;
}

/** Pure, so each state can be rendered without a backend. */
export function HelperAppRow({ app, busy, blocked = false, waiting = false, error, onUpdate, onCancel, onOpenPage }: HelperAppRowProps) {
  const t = useT();
  const { update, installed, job } = app;
  if (!installed) return null;
  const running = isRunning(job);
  const ended = running ? null : app.job;
  const available = update.state === "available";
  const route = installed.update_route;
  const offered = app.offer?.action === "update";
  // Also after a failed update: the publisher's page is the other way to get it.
  const showPage = available && !running && (route === "needs_admin" || route === "start_normally" || route === "elsewhere" || ended?.state === "failed" || (!app.winget_available && route !== "itself"));
  return (
    <li className="helper-app-row">
      <div className="helper-app-row-text">
        <strong>{app.name}</strong> <span className="num muted">{installed.version ?? t("helperApps.unknown")}</span>{" "}
        {running ? (
          <span role="status">{t(job.state === "checking" ? "helperApps.checking" : job.state === "finishing" ? "helperApps.finishing" : "helperApps.updating", { app: app.name })}</span>
        ) : waiting ? (
          <Status tone="neutral">{t("helperApps.waitingTurn")}</Status>
        ) : available ? (
          <Status tone="accent">{t("helperApps.updateAvailable", { app: app.name, from: update.from, to: update.to })}</Status>
        ) : update.state === "up_to_date" ? (
          <Status tone="ok">{t("helperApps.upToDate")}</Status>
        ) : (
          <Status tone="neutral">{t("helperApps.updateUnknown")}</Status>
        )}
        <p className="field-hint">{t(`helperApps.what.${app.id}`)}</p>
        {update.state === "unknown" && update.problem && <p className="field-hint">{update.problem}</p>}
        {running && job.state === "running" && job.scope === "everyone" && <p role="status">{t("helperApps.lookForQuestion")}</p>}
        {!running && route === "itself" && <p className="field-hint">{t("helperApps.route.itself", { app: app.name })}</p>}
        {!running && available && (route === "needs_admin" || route === "start_normally" || route === "elsewhere") && <p className="field-hint">{t(`helperApps.route.${route}`, { app: app.name })}</p>}
        {!running && available && route === "here_asking_windows" && <AsksWindows app={app} />}
        {!running && offered && <p className="field-hint">{t("helperApps.termsNoteUpdate", { publisher: app.publisher })}</p>}
        {ended?.action === "update" && <RowResult app={app} job={ended} />}
        {error != null && (
          <p className="field-error" role="alert">
            {errorText(toAppError(error), t)}
          </p>
        )}
      </div>
      <div className="helper-app-row-actions">
        {running && job.state === "running" && (
          <Button size="sm" icon={X} onClick={() => onCancel(job.id)} busy={busy}>
            {t("helperApps.stop")}
          </Button>
        )}
        {!running && offered && (
          <Button size="sm" variant="primary" icon={Download} onClick={onUpdate} busy={busy} disabled={blocked} title={app.offer?.command}>
            {t("helperApps.update")}
          </Button>
        )}
        {showPage && (
          <Button size="sm" icon={ExternalLink} onClick={onOpenPage}>
            {t("helperApps.officialPage")}
          </Button>
        )}
      </div>
    </li>
  );
}

/** How the last update of this program ended. */
function RowResult({ app, job }: { app: HelperApp; job: HelperJob }) {
  const t = useT();
  const goesOn = job.scope === "everyone" ? ` ${t("helperApps.mayContinue")}` : "";
  // Stopped, but the installer finished all the same.
  if (job.state === "done" || (job.state === "cancelled" && job.version)) {
    return (
      <p role="status">
        <Status tone="ok">{t("helperApps.done", { app: app.name, version: job.version ?? "" })}</Status>
      </p>
    );
  }
  if (job.state === "cancelled") {
    return <p role="status">{job.failure === "declined_in_installer" ? t("helperApps.declined", { app: app.name }) : t("helperApps.cancelledThere", { app: app.name }) + goesOn}</p>;
  }
  return (
    <div role="alert">
      <Status tone="danger">{t("helperApps.updateFailed", { app: app.name })}</Status>
      <p className="field-hint">
        {t(`helperApps.why.${job.failure ?? "other"}`, { app: app.name })}
        {job.failure === "timed_out" && goesOn}
      </p>
      {job.details && (
        <details className="helper-app-details">
          <summary>{t("helperApps.details")}</summary>
          <code className="mono selectable">{job.details}</code>
        </details>
      )}
    </div>
  );
}
