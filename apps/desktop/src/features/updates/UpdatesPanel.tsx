import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, RefreshCw, RotateCcw } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, ErrorState, Panel, Skeleton, Status, Switch } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";
import { usePreferenceState } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { UPDATE_STATUS_KEY, updatesApi, type DownloadOutcome, type DownloadProgress, type UpdateInfo } from "./api";
import { downloadPercent, releaseDate } from "./updates";

/** Settings → Updates: current version, check, download (signature-verified), install on restart. */
export function UpdatesPanel() {
  const client = useQueryClient();
  const status = useQuery({ queryKey: UPDATE_STATUS_KEY, queryFn: updatesApi.status, enabled: hasBackend() });
  const refresh = () => void client.invalidateQueries({ queryKey: UPDATE_STATUS_KEY });
  const [checked, setChecked] = useState(false);
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [outcome, setOutcome] = useState<DownloadOutcome | null>(null);
  const [confirming, setConfirming] = useState(false);

  const check = useMutation({
    mutationFn: updatesApi.check,
    onMutate: () => setOutcome(null),
    onSuccess: () => setChecked(true),
    onSettled: refresh,
  });
  const download = useMutation({
    mutationFn: () => {
      setProgress(null);
      setOutcome(null);
      return updatesApi.download(setProgress);
    },
    onSuccess: (result) => {
      setOutcome(result);
      if (result.status === "ready") setConfirming(true);
    },
    onSettled: refresh,
  });
  const install = useMutation({
    mutationFn: updatesApi.install,
    onError: (e) => {
      setConfirming(false);
      toast("error", t("updates.installFailed"), e.message);
    },
    onSettled: refresh,
  });

  const s = status.data;
  if (!hasBackend()) return null;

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
            <p className="field-hint">{s.not_configured_reason}</p>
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
          <div className="toolbar">
            <Button icon={RefreshCw} onClick={() => check.mutate()} busy={check.isPending} disabled={download.isPending}>
              {t("updates.check")}
            </Button>
          </div>

          {check.error && <ErrorState compact error={check.error} title={t("updates.checkFailed")} />}
          {checked && !check.isPending && !check.error && !s.available && <p><Status tone="ok">{t("updates.upToDate")}</Status> {t("updates.newest", { version: s.current_version })}</p>}

          {s.available && (
            <AvailableUpdate
              update={s.available}
              downloaded={s.downloaded}
              canInstall={s.can_install}
              downloading={download.isPending}
              progress={progress}
              onDownload={() => download.mutate()}
              onInstall={() => setConfirming(true)}
            />
          )}

          {download.error && <ErrorState compact error={download.error} title={t("updates.downloadFailed")} />}
          {outcome?.status === "signature_rejected" && (
            <div className="stack" role="alert">
              <p>
                <Status tone="danger">{t("updates.signatureFailed")}</Status> {t("updates.signatureBody", { version: outcome.version })}
              </p>
              <p className="field-hint">
                {t("updates.signatureWhy")} {t("updates.details")} <span className="mono selectable">{outcome.detail}</span>
              </p>
            </div>
          )}
        </div>
      )}

      <ConfirmDialog
        open={confirming && !!s?.downloaded}
        onClose={() => setConfirming(false)}
        onConfirm={() => install.mutate()}
        title={t("updates.restartTitle")}
        confirmLabel={t("updates.restartInstall")}
        busy={install.isPending}
      >
        <p>
          {t("updates.restartBody", { version: s?.available?.version ?? "" })}
        </p>
        <p className="field-hint">{t("updates.dataUntouched")}</p>
      </ConfirmDialog>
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
        {date ? ` ${t("updates.released", { date })}` : ""}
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
          <Button variant="primary" icon={RotateCcw} onClick={onInstall} disabled={!canInstall}>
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
