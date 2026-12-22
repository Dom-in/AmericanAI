/**
 * One helper app (Claude Code, for example): what it is, who makes it,
 * where it comes from and what a click does, then the install as it happens.
 *
 * Self-contained: it loads its own data and needs no company or employee.
 * See README.md for how to place it.
 */
import { Download, ExternalLink, RotateCcw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button, ErrorState, Skeleton, Spinner, Status } from "@/components/ui";
import { hasBackend, toAppError } from "@/lib/api";
import { helperAppsApi, type HelperApp, type HelperAppId, type HelperJob } from "@/lib/api-helper-apps";
import { formatList, useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { AsksWindows } from "./AsksWindows";
import { isRunning } from "./logic";
import { useHelperApps, useHelperJob } from "./useHelperApp";
import "./helper-apps.css";

export interface HelperAppCardProps {
  appId: HelperAppId;
  /** Called once when the app is there and works: found at first look, or just installed. */
  onReady?: () => void;
}

export function HelperAppCard({ appId, onReady }: HelperAppCardProps) {
  const t = useT();
  const apps = useHelperApps();
  const app = apps.data?.find((a) => a.id === appId);
  const job = useHelperJob(app);
  const [pageError, setPageError] = useState<unknown>(null);

  const ready = !!app?.installed?.version && !isRunning(app.job);
  const told = useRef(false);
  const onReadyRef = useRef(onReady);
  onReadyRef.current = onReady;
  useEffect(() => {
    if (!ready || told.current) return;
    told.current = true;
    onReadyRef.current?.();
  }, [ready]);

  if (!hasBackend()) return null;
  if (apps.error && !app) return <ErrorState compact error={apps.error} title={t("helperApps.lookFailed")} onRetry={() => void apps.refetch()} />;
  if (!app) return <Skeleton lines={3} />;
  return (
    <HelperAppCardView
      app={app}
      busy={job.start.isPending || job.cancel.isPending}
      error={job.start.error ?? job.cancel.error ?? job.pollError ?? pageError}
      onStart={() => job.start.mutate()}
      onCancel={(id) => job.cancel.mutate(id)}
      onOpenPage={(page) => {
        setPageError(null);
        helperAppsApi.openPage(app.id, page).catch(setPageError);
      }}
      onLookAgain={() => void apps.refetch()}
    />
  );
}

export interface HelperAppCardViewProps {
  app: HelperApp;
  busy: boolean;
  error: unknown;
  onStart: () => void;
  onCancel: (jobId: string) => void;
  onOpenPage: (page: "official" | "terms") => void;
  onLookAgain: () => void;
}

/** Pure, so each state can be rendered without a backend. */
export function HelperAppCardView({ app, busy, error, onStart, onCancel, onOpenPage, onLookAgain }: HelperAppCardViewProps) {
  const t = useT();
  const { installed, offer, job } = app;
  const names = { app: app.name, publisher: app.publisher };
  const running = isRunning(job);
  const updating = offer?.action === "update";

  return (
    <section className="helper-app" aria-label={app.name}>
      <header className="helper-app-head">
        <h3 className="helper-app-name">{app.name}</h3>
        {running ? null : installed ? (
          <Status tone={installed.version ? "ok" : "warn"}>{installed.version ? t("helperApps.installed", { version: installed.version }) : t("helperApps.installedUnknown")}</Status>
        ) : (
          <Status tone="neutral">{t("helperApps.notInstalled")}</Status>
        )}
      </header>
      <p className="helper-app-what">{t(`helperApps.what.${app.id}`)}</p>

      {running && <RunningJob job={job} names={names} busy={busy} onCancel={onCancel} />}
      {!running && job && <EndedJob job={job} name={app.name} there={!!installed} />}
      {installed?.problem && <p className="field-hint">{installed.problem}</p>}
      {app.update.state === "available" && !running && <p>{t("helperApps.updateAvailable", { app: app.name, from: app.update.from, to: app.update.to })}</p>}

      {!running && (offer || !installed) && (
        <>
          <dl className="helper-app-facts">
            <dt>{t("helperApps.madeBy")}</dt>
            <dd>{app.publisher}</dd>
            <dt>{t("helperApps.from")}</dt>
            <dd className="selectable">{app.download_host}</dd>
          </dl>
          {offer ? (
            <>
              <p>{t(updating ? "helperApps.whatHappensUpdate" : "helperApps.whatHappens", names)}</p>
              {offer.scope === "everyone" && <AsksWindows app={app} />}
              {offer.scope === "user" && app.may_ask_admin && <p className="helper-app-note">{t("helperApps.mayAskAdmin", names)}</p>}
              {app.left_out.length > 0 && <p className="helper-app-note">{t("helperApps.leftOut", { ...names, items: formatList(app.left_out) })}</p>}
              <p className="field-hint">
                {t("helperApps.termsNote", names)}{" "}
                <button type="button" className="link-btn" onClick={() => onOpenPage("terms")}>
                  {t("helperApps.readTerms")}
                </button>
              </p>
            </>
          ) : (
            <p>{t(app.winget_available ? "helperApps.waitForOther" : "helperApps.noWinget", names)}</p>
          )}
          <div className="toolbar">
            {offer && (
              <Button variant="primary" icon={Download} onClick={onStart} busy={busy}>
                {t(updating ? "helperApps.update" : "helperApps.install")}
              </Button>
            )}
            <Button variant={offer ? "ghost" : app.winget_available ? "secondary" : "primary"} icon={ExternalLink} onClick={() => onOpenPage("official")}>
              {t("helperApps.officialPage")}
            </Button>
            {!offer && (
              <Button variant="ghost" icon={RotateCcw} onClick={onLookAgain}>
                {t("helperApps.lookAgain")}
              </Button>
            )}
          </div>
          {offer && (
            <details className="helper-app-details">
              <summary>{t("helperApps.exactly")}</summary>
              <code className="mono selectable">{offer.command}</code>
              <p className="field-hint">{t("helperApps.checksum", names)}</p>
            </details>
          )}
        </>
      )}

      {error != null && (
        <p className="field-error" role="alert">
          {errorText(toAppError(error), t)}
        </p>
      )}
    </section>
  );
}

function RunningJob({ job, names, busy, onCancel }: { job: HelperJob; names: { app: string }; busy: boolean; onCancel: (jobId: string) => void }) {
  const t = useT();
  const text = job.state === "checking" ? "helperApps.checking" : job.state === "finishing" ? "helperApps.finishing" : job.action === "update" ? "helperApps.updating" : "helperApps.installing";
  return (
    <div className="helper-app-job" role="status">
      <Spinner label={t(text, names)} />
      {job.state === "running" && (
        <>
          <p className="field-hint">
            {t("helperApps.noProgress")} {job.scope === "everyone" && t("helperApps.lookForQuestion")}
          </p>
          <div>
            <Button size="sm" icon={X} onClick={() => onCancel(job.id)} busy={busy}>
              {t("helperApps.stop")}
            </Button>
          </div>
        </>
      )}
    </div>
  );
}

function EndedJob({ job, name, there }: { job: HelperJob; name: string; there: boolean }) {
  const t = useT();
  // Stopped, but the installer finished all the same.
  if (job.state === "done" || (job.state === "cancelled" && job.version)) {
    return there ? (
      <p role="status">
        <Status tone="ok">{t("helperApps.done", { app: name, version: job.version ?? "" })}</Status>
      </p>
    ) : null;
  }
  if (job.state === "cancelled") {
    if (job.failure === "declined_in_installer") return <p role="status">{t("helperApps.declined", { app: name })}</p>;
    return (
      <p role="status">
        {t(there ? "helperApps.cancelledThere" : "helperApps.cancelled", { app: name })} {job.scope === "everyone" && t("helperApps.mayContinue")}
      </p>
    );
  }
  return (
    <div role="alert">
      <p>
        <Status tone="danger">{t(job.action === "update" ? "helperApps.updateFailed" : "helperApps.installFailed", { app: name })}</Status>
      </p>
      <p>
        {t(`helperApps.why.${job.failure ?? "other"}`, { app: name })} {job.failure === "timed_out" && job.scope === "everyone" && t("helperApps.mayContinue")}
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
