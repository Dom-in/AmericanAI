import { CircleAlert, Download, RotateCcw } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui";
import { HelperUpdateBanner } from "@/features/helper-apps/HelperUpdateBanner";
import { formatBytes } from "@/lib/format";
import { t, useT } from "@/lib/i18n";
import { bannerPhase, updateOf, type Phase, type UpdateState } from "./machine";
import { RestartDialog } from "./RestartDialog";
import { updateActions, useUpdateState, useUpdateSync } from "./store";
import { downloadPercent } from "./updates";
import { WhatsNewDialog } from "./WhatsNewDialog";
import "./updates.css";

/**
 * One calm line at the top of the window when a newer signed version is found,
 * and while it downloads, waits for a restart or failed. Mount once: it also
 * keeps the update state in step with the backend.
 */
export function UpdateBanner() {
  useT();
  useUpdateSync();
  const state = useUpdateState();
  const [notesOpen, setNotesOpen] = useState(false);
  const update = updateOf(state.phase);
  return (
    <>
      <UpdateBannerView state={state} now={Date.now()} onWhatsNew={() => setNotesOpen(true)} />
      <HelperUpdateBanner hidden={(bannerPhase(state, Date.now())?.kind ?? "idle") !== "idle"} />
      <WhatsNewDialog
        open={notesOpen && !!update}
        update={update}
        onClose={() => setNotesOpen(false)}
        onUpdate={
          state.phase.kind === "available"
            ? () => {
                setNotesOpen(false);
                void updateActions.download();
              }
            : null
        }
      />
      <RestartDialog />
    </>
  );
}

/** The banner for one state. Pure, so the states can be rendered without a backend. */
export function UpdateBannerView({ state, now, onWhatsNew }: { state: UpdateState; now: number; onWhatsNew: () => void }) {
  const phase = bannerPhase(state, now);
  if (!phase || phase.kind === "idle") return null;
  const problem = phase.kind === "rejected" || phase.kind === "failed" || phase.kind === "withdrawn";
  const Icon = problem ? CircleAlert : phase.kind === "ready" ? RotateCcw : Download;
  const percent = phase.kind === "downloading" ? downloadPercent(phase.progress) : null;
  return (
    <div className="update-banner" data-tone={problem ? "warn" : "info"} role={problem ? "alert" : "status"} aria-label={t("updateBar.region")}>
      <Icon size={16} aria-hidden />
      <p className="update-banner-text selectable">{bannerText(phase, state)}</p>
      {percent !== null && <progress className="update-banner-progress" max={100} value={percent} aria-label={`${percent}%`} />}
      <div className="update-banner-actions">
        <BannerActions phase={phase} canInstall={state.canInstall} onWhatsNew={onWhatsNew} />
      </div>
    </div>
  );
}

function bannerText(phase: Exclude<Phase, { kind: "idle" }>, { waitingForWork, replaced }: UpdateState): string {
  const version = phase.update?.version ?? "";
  switch (phase.kind) {
    case "available":
      return t(replaced ? "updateBar.replaced" : "updateBar.available", { version });
    case "downloading": {
      const p = phase.progress;
      if (p && p.total_bytes) return t("updateBar.downloadingOf", { version, done: formatBytes(p.downloaded_bytes), total: formatBytes(p.total_bytes) });
      if (p) return t("updateBar.downloadingBytes", { version, done: formatBytes(p.downloaded_bytes) });
      return t("updateBar.downloading", { version });
    }
    case "ready":
      return waitingForWork ? `${t("updateBar.ready", { version })} ${t("updateBar.waiting")}` : t("updateBar.ready", { version });
    case "installing":
      return t("updateBar.installing", { version });
    case "rejected":
      return t("updateBar.rejected", { version });
    case "withdrawn":
      return t("updateBar.withdrawn", { version });
    case "failed": {
      // The updater reports a dropped download as a failed check; say what happened instead.
      const offline = phase.failure.stage === "download" && phase.failure.code === "update.check_failed";
      const reason = offline ? t("updateBar.connectionFailed") : phase.failure.message;
      if (phase.failure.stage === "check") return t("updateBar.checkFailed", { reason });
      return t(phase.failure.stage === "download" ? "updateBar.downloadFailed" : "updateBar.installFailed", { version, reason });
    }
  }
}

function BannerActions({ phase, canInstall, onWhatsNew }: { phase: Phase; canInstall: boolean; onWhatsNew: () => void }) {
  const notes = (
    <Button size="sm" variant="ghost" onClick={onWhatsNew}>
      {t("updateBar.whatsNew")}
    </Button>
  );
  const later = (
    <Button size="sm" variant="ghost" onClick={updateActions.dismiss} title={t("updateBar.laterHint")}>
      {t("updateBar.later")}
    </Button>
  );
  switch (phase.kind) {
    case "available":
      return (
        <>
          <Button size="sm" variant="primary" icon={Download} onClick={() => void updateActions.download()}>
            {t("updateBar.updateNow")}
          </Button>
          {notes}
          {later}
        </>
      );
    case "ready":
      return (
        <>
          <Button size="sm" variant="primary" icon={RotateCcw} onClick={updateActions.openRestart} disabled={!canInstall} title={canInstall ? undefined : t("updates.devBuild")}>
            {t("updateBar.restartToFinish")}
          </Button>
          {notes}
          {later}
        </>
      );
    case "withdrawn":
      return (
        <Button size="sm" variant="ghost" onClick={updateActions.clearFailure}>
          {t("updateBar.dismiss")}
        </Button>
      );
    case "rejected":
    case "failed":
      return (
        <>
          <Button size="sm" onClick={() => void updateActions.retry()}>
            {t("common.retry")}
          </Button>
          <Button size="sm" variant="ghost" onClick={updateActions.clearFailure}>
            {t("updateBar.dismiss")}
          </Button>
        </>
      );
    default:
      return null;
  }
}
