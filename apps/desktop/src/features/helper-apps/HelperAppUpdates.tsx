/** In the Updates part of Settings: the helper apps on this computer, and whether a newer version is published. */
import { Download, ExternalLink, RefreshCw, X } from "lucide-react";
import { useState } from "react";
import { Button, ErrorState, Panel, Skeleton, Status } from "@/components/ui";
import { hasBackend, toAppError } from "@/lib/api";
import { helperAppsApi, type HelperApp } from "@/lib/api-helper-apps";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { isRunning, useCheckHelperApps, useHelperApps, useHelperJob } from "./useHelperApp";
import "./helper-apps.css";

export function HelperAppUpdates() {
  const t = useT();
  const apps = useHelperApps();
  const check = useCheckHelperApps();
  if (!hasBackend()) return null;
  const installed = apps.data?.filter((a) => a.installed);
  return (
    <Panel title={t("helperApps.panelTitle")}>
      {apps.error && !installed ? (
        <ErrorState compact error={apps.error} title={t("helperApps.lookFailed")} onRetry={() => void apps.refetch()} />
      ) : !installed ? (
        <Skeleton lines={3} />
      ) : (
        <div className="stack">
          <p className="field-hint">{t("helperApps.panelHint")}</p>
          {installed.length === 0 ? (
            <p>{t("helperApps.noneInstalled")}</p>
          ) : (
            <>
              <ul className="helper-app-list">
                {installed.map((a) => (
                  <Row key={a.id} app={a} />
                ))}
              </ul>
              <div className="toolbar">
                <Button icon={RefreshCw} onClick={() => check.mutate()} busy={check.isPending}>
                  {t("helperApps.check")}
                </Button>
              </div>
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

function Row({ app }: { app: HelperApp }) {
  const { start, cancel, pollError } = useHelperJob(app);
  const [pageError, setPageError] = useState<unknown>(null);
  return (
    <HelperAppRow
      app={app}
      busy={start.isPending || cancel.isPending}
      error={start.error ?? cancel.error ?? pollError ?? pageError}
      onUpdate={() => start.mutate()}
      onCancel={(id) => cancel.mutate(id)}
      onOpenPage={() => {
        setPageError(null);
        helperAppsApi.openPage(app.id, "official").catch(setPageError);
      }}
    />
  );
}

/** Pure, so each state can be rendered without a backend. */
export function HelperAppRow({ app, busy, error, onUpdate, onCancel, onOpenPage }: { app: HelperApp; busy: boolean; error: unknown; onUpdate: () => void; onCancel: (jobId: string) => void; onOpenPage: () => void }) {
  const t = useT();
  const { update, installed, job } = app;
  if (!installed) return null;
  const running = isRunning(job);
  const available = update.state === "available";
  return (
    <li className="helper-app-row">
      <div className="helper-app-row-text">
        <strong>{app.name}</strong> <span className="num muted">{installed.version ?? t("helperApps.unknown")}</span>{" "}
        {running ? (
          <span role="status">{t(job.state === "checking" ? "helperApps.checking" : "helperApps.updating", { app: app.name })}</span>
        ) : available ? (
          <Status tone="accent">{t("helperApps.updateAvailable", { app: app.name, from: update.from, to: update.to })}</Status>
        ) : update.state === "up_to_date" ? (
          <Status tone="ok">{t("helperApps.upToDate")}</Status>
        ) : (
          <Status tone="neutral">{t("helperApps.updateUnknown")}</Status>
        )}
        {update.state === "unknown" && update.problem && <p className="field-hint">{update.problem}</p>}
        {!running && installed.update_route === "itself" && <p className="field-hint">{t("helperApps.route.itself", { app: app.name })}</p>}
        {!running && available && (installed.update_route === "needs_admin" || installed.update_route === "elsewhere") && (
          <p className="field-hint">{t(`helperApps.route.${installed.update_route}`, { app: app.name })}</p>
        )}
        {!running && app.offer?.action === "update" && <p className="field-hint">{t("helperApps.termsNoteUpdate", { publisher: app.publisher })}</p>}
        {job?.state === "failed" && (
          <div role="alert">
            <Status tone="danger">{t(job.action === "update" ? "helperApps.updateFailed" : "helperApps.installFailed", { app: app.name })}</Status>
            <p className="field-hint">{t(`helperApps.why.${job.failure ?? "other"}`, { app: app.name })}</p>
          </div>
        )}
        {error != null && (
          <p className="field-error" role="alert">
            {errorText(toAppError(error), t)}
          </p>
        )}
      </div>
      {running
        ? job.state === "running" && (
            <Button size="sm" icon={X} onClick={() => onCancel(job.id)} busy={busy}>
              {t("helperApps.stop")}
            </Button>
          )
        : app.offer?.action === "update"
          ? (
              <Button size="sm" variant="primary" icon={Download} onClick={onUpdate} busy={busy} title={app.offer.command}>
                {t("helperApps.update")}
              </Button>
            )
          : available &&
            installed.update_route !== "itself" && (
              <Button size="sm" icon={ExternalLink} onClick={onOpenPage}>
                {t("helperApps.officialPage")}
              </Button>
            )}
    </li>
  );
}
