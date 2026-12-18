import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, RefreshCw, RotateCcw } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, ErrorState, Panel, Skeleton, Status } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { formatBytes } from "@/lib/format";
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
      toast("error", "The update could not be installed", e.message);
    },
    onSettled: refresh,
  });

  const s = status.data;
  if (!hasBackend()) return null;

  return (
    <Panel title="Updates">
      {status.error ? (
        <ErrorState compact error={status.error} title="The update status could not be read" onRetry={() => void status.refetch()} />
      ) : !s ? (
        <Skeleton lines={2} />
      ) : !s.configured ? (
        <dl className="dl settings-dl">
          <dt>Installed version</dt>
          <dd className="num">{s.current_version}</dd>
          <dt>Updates</dt>
          <dd>
            <Status tone="neutral">Updates are not configured</Status>
            <p className="field-hint">{s.not_configured_reason}</p>
          </dd>
        </dl>
      ) : (
        <div className="stack">
          <dl className="dl settings-dl">
            <dt>Installed version</dt>
            <dd className="num">{s.current_version}</dd>
            <dt>Update source</dt>
            <dd>
              {s.endpoint_hosts.join(", ")}
              <p className="field-hint">Every update is checked against the signing key built into this version before it is kept. An update that does not match is discarded.</p>
            </dd>
          </dl>

          <div className="toolbar">
            <Button icon={RefreshCw} onClick={() => check.mutate()} busy={check.isPending} disabled={download.isPending}>
              Check for updates
            </Button>
          </div>

          {check.error && <ErrorState compact error={check.error} title="Checking for updates failed" />}
          {checked && !check.isPending && !check.error && !s.available && <p><Status tone="ok">Up to date</Status> {s.current_version} is the newest version offered.</p>}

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

          {download.error && <ErrorState compact error={download.error} title="The update could not be downloaded" />}
          {outcome?.status === "signature_rejected" && (
            <div className="stack" role="alert">
              <p>
                <Status tone="danger">Signature check failed</Status> The download for version {outcome.version} does not match the signing key built into this app. It was discarded and nothing was installed.
              </p>
              <p className="field-hint">
                This happens if the file was altered or corrupted on the way, or if the release was signed with a different key. Do not install it by hand. Details: <span className="mono selectable">{outcome.detail}</span>
              </p>
            </div>
          )}
        </div>
      )}

      <ConfirmDialog
        open={confirming && !!s?.downloaded}
        onClose={() => setConfirming(false)}
        onConfirm={() => install.mutate()}
        title="Restart to install the update?"
        confirmLabel="Restart and install"
        busy={install.isPending}
      >
        <p>
          AmericanAI will close, install version {s?.available?.version} and start again. Running automations and connected tool servers are stopped first; work that was in progress is picked up again after the restart, as after any restart.
        </p>
        <p className="field-hint">Your data folder is not touched by the installer.</p>
      </ConfirmDialog>
    </Panel>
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
        <Status tone="accent">Version {update.version} is available</Status>
        {date ? ` Released ${date}.` : ""}
      </p>
      {update.notes ? (
        <div>
          <p className="field-hint">Release notes</p>
          <p className="selectable" style={{ whiteSpace: "pre-wrap" }}>
            {update.notes}
          </p>
        </div>
      ) : (
        <p className="field-hint">This release has no notes.</p>
      )}
      <div className="toolbar">
        {downloaded ? (
          <Button variant="primary" icon={RotateCcw} onClick={onInstall} disabled={!canInstall}>
            Restart and install
          </Button>
        ) : (
          <Button variant="primary" icon={Download} onClick={onDownload} busy={downloading}>
            Download and install
          </Button>
        )}
        {downloading && (
          <span className="muted num" aria-live="polite">
            {percent !== null ? `${percent}%` : progress ? formatBytes(progress.downloaded_bytes) : "Starting"}
          </span>
        )}
      </div>
      {!canInstall && <p className="field-hint">This is a development build: updates can be checked and downloaded here but not installed.</p>}
    </div>
  );
}
