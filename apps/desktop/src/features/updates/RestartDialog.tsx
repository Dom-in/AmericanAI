import { useEffect, useRef, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import { usePauseChange } from "@/features/pauses/usePauses";
import { announce } from "@/lib/announce";
import { toAppError } from "@/lib/api";
import { t } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { useCompanies, useWorkCounts } from "@/lib/queries";
import { useActiveTurnCount } from "@/lib/turns";
import { updateActions, useUpdateState } from "./store";

/**
 * The confirmation before installing, which restarts the app. With work in
 * progress it says so and offers to wait, or to pause new work and wait,
 * before "Restart anyway". Nothing restarts without a click here.
 */
export function RestartDialog() {
  const state = useUpdateState();
  const work = useWorkCounts();
  const generating = useActiveTurnCount();
  const companies = useCompanies();
  const pause = usePauseChange();
  const [pauseError, setPauseError] = useState<string | null>(null);
  const [paused, setPaused] = useState(false);
  const working = work.data?.working ?? 0;
  const busy = working + generating > 0;
  const version = state.phase.kind === "ready" || state.phase.kind === "installing" ? state.phase.update.version : "";

  // Waiting was chosen: say once when the work has finished. Restarting still needs a click.
  const wasBusy = useRef(busy);
  useEffect(() => {
    if (state.waitingForWork && wasBusy.current && !busy) announce(t("updateBar.workFinished"));
    wasBusy.current = busy;
  }, [busy, state.waitingForWork]);

  const pauseAndWait = async () => {
    setPauseError(null);
    try {
      const reason = t("updateBar.pauseReason", { version });
      for (const c of companies.data ?? []) {
        try {
          await pause.mutateAsync({ action: "pause", scope: { kind: "company", id: c.id }, reason });
        } catch (e) {
          // Already paused is what was wanted.
          if (toAppError(e).code !== "conflict") throw e;
        }
      }
      setPaused(true);
      updateActions.waitForWork(true);
    } catch (e) {
      setPauseError(errorText(e, t));
    }
  };

  return (
    <RestartDialogView
      open={state.restartOpen}
      version={version}
      canInstall={state.canInstall}
      installing={state.phase.kind === "installing"}
      working={working}
      generating={generating}
      pausing={pause.isPending}
      paused={paused}
      pauseError={pauseError}
      onClose={updateActions.closeRestart}
      onWait={() => updateActions.waitForWork(true)}
      onPause={busy && (companies.data?.length ?? 0) > 0 ? () => void pauseAndWait() : null}
      onRestart={() => void updateActions.install()}
    />
  );
}

export interface RestartDialogViewProps {
  open: boolean;
  version: string;
  canInstall: boolean;
  installing: boolean;
  working: number;
  generating: number;
  pausing: boolean;
  paused: boolean;
  pauseError: string | null;
  onClose: () => void;
  onWait: () => void;
  onPause: (() => void) | null;
  onRestart: () => void;
}

/** Pure, so both cases can be rendered without a backend. */
export function RestartDialogView(p: RestartDialogViewProps) {
  const busy = p.working + p.generating > 0;
  return (
    <Dialog
      open={p.open}
      onClose={p.onClose}
      title={busy ? t("updateBar.busyTitle") : t("updates.restartTitle")}
      size={busy ? "md" : "sm"}
      footer={
        busy ? (
          <>
            <Button variant="ghost" onClick={p.onWait} data-autofocus>
              {t("updateBar.wait")}
            </Button>
            {p.onPause && (
              <Button onClick={p.onPause} busy={p.pausing}>
                {t("updateBar.pauseAndWait")}
              </Button>
            )}
            <Button variant="danger" onClick={p.onRestart} busy={p.installing} why={!p.canInstall && t("updates.devBuild")}>
              {t("updateBar.restartAnyway")}
            </Button>
          </>
        ) : (
          <>
            <Button variant="ghost" onClick={p.onClose} data-autofocus>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" onClick={p.onRestart} busy={p.installing} why={!p.canInstall && t("updates.devBuild")}>
              {t("updates.restartInstall")}
            </Button>
          </>
        )
      }
    >
      <div className="confirm-body">
        {busy && (
          <>
            <p>
              <strong>{[p.working > 0 && t("app.employeesWorking", { count: p.working }), p.generating > 0 && t("app.repliesGenerating", { count: p.generating })].filter(Boolean).join(", ")}</strong>
            </p>
            <p>{t("updateBar.busyBody")}</p>
          </>
        )}
        <p>{t("updates.restartBody", { version: p.version })}</p>
        <p className="field-hint">{t("updates.dataUntouched")}</p>
        {!p.canInstall && <p className="field-hint">{t("updates.devBuild")}</p>}
        {p.paused && <p className="field-hint">{t("updateBar.paused")}</p>}
        {p.pauseError && (
          <p role="alert">
            <strong>{t("updateBar.pauseFailed")}</strong> {p.pauseError}
          </p>
        )}
      </div>
    </Dialog>
  );
}
