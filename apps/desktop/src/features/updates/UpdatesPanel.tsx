import { useQuery } from "@tanstack/react-query";
import { Download, RefreshCw, RotateCcw } from "lucide-react";
import { useEffect, useRef } from "react";
import { useLocation } from "react-router";
import { Button, ErrorState, Panel, Skeleton, Status, Switch } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { usePreferenceState } from "@/lib/queries";
import { UPDATE_STATUS_KEY, updatesApi, type DownloadProgress, type UpdateInfo } from "./api";
import { updateOf } from "./machine";
import { updateActions, useUpdateState } from "./store";
import { FOCUS_UPDATES } from "./VersionControl";
import { downloadPercent, failureReason, releaseDate } from "./updates";

/** Settings → Updates: current version, check, download (signature-verified), install on restart. */
export function UpdatesPanel() {
  const status = useQuery({ queryKey: UPDATE_STATUS_KEY, queryFn: updatesApi.status, enabled: hasBackend() });
  // Shared with the top banner and the status-bar version, so a download started there shows here.
  const flow = useUpdateState();
  const checkBar = useRef<HTMLDivElement>(null);
  const at = useLocation().state as { focus?: string; part?: string } | null;
  const focus = at?.part ? undefined : at?.focus;
  useEffect(() => {
    if (focus !== FOCUS_UPDATES.focus || !status.data) return;
    const button = checkBar.current?.querySelector("button");
    button?.scrollIntoView({ block: "center" });
    button?.focus();
  }, [focus, status.data]);

  const s = status.data;
  if (!hasBackend()) return null;
  const phase = flow.phase;
  const available = updateOf(phase);
  const downloading = phase.kind === "downloading";

  return (
    <Panel title={t("updates.title")}>
      {status.error ? (
        <ErrorState compact error={status.error} title={t("updates.statusFailed")} onRetry={() => void status.refetch()} />
      ) : !s ? (
        <Skeleton lines={2} />
      ) : !s.configured ? (
        <dl className="dl settings-dl">
          <dt>{t("updates.installedVersion")}</dt>
          <dd className="num">{s.current_version}</dd>
          <dt>{t("updates.title")}</dt>
          <dd>
            <Status tone="neutral">{t("updates.notConfigured")}</Status>
            {s.not_configured_reason && <p className="field-hint">{errorText(s.not_configured_reason, t)}</p>}
          </dd>
        </dl>
      ) : (
        <div className="stack">
          <dl className="dl settings-dl">
            <dt>{t("updates.installedVersion")}</dt>
            <dd className="num">{s.current_version}</dd>
            <dt>{t("updates.source")}</dt>
            <dd>
              {s.endpoint_hosts.join(", ")}
              <p className="field-hint">{t("updates.sourceHint")}</p>
            </dd>
          </dl>

          <AutoCheckSwitch />
          <div className="toolbar" ref={checkBar}>
            <Button icon={RefreshCw} onClick={() => void updateActions.check(true)} busy={flow.checking} disabled={downloading || phase.kind === "installing"}>
              {t("updates.check")}
            </Button>
          </div>

          {phase.kind === "failed" && phase.failure.stage === "check" && <p role="alert"><Status tone="danger">{t("updateBar.checkFailed", { reason: failureReason(phase.failure) })}</Status></p>}
          {flow.upToDateAt !== null && !flow.checking && phase.kind === "idle" && <p><Status tone="ok">{t("updates.newest", { version: s.current_version })}</Status></p>}

          {available && phase.kind !== "rejected" && phase.kind !== "withdrawn" && !(phase.kind === "failed" && phase.failure.stage === "check") && (
            <AvailableUpdate
              update={available}
              downloaded={phase.kind === "ready" || (phase.kind === "failed" && phase.failure.stage === "install")}
              canInstall={s.can_install}
              downloading={downloading}
              progress={downloading ? phase.progress : null}
              onDownload={() => void updateActions.download()}
              onInstall={updateActions.openRestart}
            />
          )}

          {phase.kind === "failed" && phase.failure.stage !== "check" && (
            <p role="alert">
              <Status tone="danger">{t(phase.failure.stage === "download" ? "updateBar.downloadFailed" : "updateBar.installFailed", { version: available?.version ?? "", reason: failureReason(phase.failure) })}</Status>
            </p>
          )}
          {phase.kind === "withdrawn" && <p role="alert">{t("updateBar.withdrawn", { version: phase.update.version })}</p>}
          {phase.kind === "rejected" && (
            <div className="stack" role="alert">
              <p>
                <Status tone="danger">{t("updates.signatureFailed")}</Status>
              </p>
              <p>{t("updates.signatureBody", { version: phase.update.version })}</p>
              <p className="field-hint">
                {t("updates.signatureWhy")} {t("updates.details")} <span className="mono selectable">{phase.detail}</span>
              </p>
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}

/** The startup check chosen in first-run setup, stored in the backend preferences. */
function AutoCheckSwitch() {
  const { preferences, update, loaded } = usePreferenceState();
  return (
    <div>
      <Switch label={t("updates.autoCheck")} checked={preferences.auto_check_updates === true} disabled={!loaded} onChange={(v) => update({ auto_check_updates: v })} />
      <p className="field-hint">{t("updates.autoCheckHint")}</p>
    </div>
  );
}

function AvailableUpdate({ update, downloaded, canInstall, downloading, progress, onDownload, onInstall }: {
  update: UpdateInfo;
  downloaded: boolean;
  canInstall: boolean;
  downloading: boolean;
  progress: DownloadProgress | null;
  onDownload: () => void;
  onInstall: () => void;
}) {
  const percent = downloadPercent(progress);
  const date = releaseDate(update.date);
  return (
    <div className="stack">
      <p>
        <Status tone="accent">{t("updates.available", { version: update.version })}</Status>
        {date ? <span className="muted"> · {t("updates.released", { date })}</span> : ""}
      </p>
      {update.notes ? (
        <div>
          <p className="field-hint">{t("updates.releaseNotes")}</p>
          <p className="selectable" style={{ whiteSpace: "pre-wrap" }}>
            {update.notes}
          </p>
        </div>
      ) : (
        <p className="field-hint">{t("updates.noNotes")}</p>
      )}
      <div className="toolbar">
        {downloaded ? (
          <Button variant="primary" icon={RotateCcw} onClick={onInstall} why={!canInstall && t("updates.devBuild")}>
            {t("updates.restartInstall")}
          </Button>
        ) : (
          <Button variant="primary" icon={Download} onClick={onDownload} busy={downloading}>
            {t("updates.downloadInstall")}
          </Button>
        )}
        {downloading && (
          <span className="muted num" aria-live="polite">
            {percent !== null ? `${percent}%` : progress ? formatBytes(progress.downloaded_bytes) : t("updates.starting")}
          </span>
        )}
      </div>
      {!canInstall && <p className="field-hint">{t("updates.devBuild")}</p>}
    </div>
  );
}
