import { Archive, Copy, FolderOpen, LayoutDashboard, Play, ScrollText, ShieldCheck, Undo2 } from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { BACKUP_KIND } from "@/lib/backups";
import { copyText } from "@/lib/clipboard";
import { formatBytes, formatDateTime } from "@/lib/format";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import type { BackupEntry } from "@/lib/api-backups";
import { recoveryApi, type RecoveryOverview, type UnfinishedRestore } from "./api";
import { BringBackDialog } from "./BringBackDialog";
import { clearStoredLayout } from "./layoutReset";

const BACKUPS_SHOWN = 5;

type Loaded<T> = { state: "loading" } | { state: "failed"; error: unknown } | { state: "ready"; value: T };

/** Loads once, and again on `reload`. Plain state: this window has no query client. */
function useLoad<T>(load: () => Promise<T>): [Loaded<T>, () => void] {
  const [result, setResult] = useState<Loaded<T>>({ state: "loading" });
  const reload = useCallback(() => {
    setResult({ state: "loading" });
    load().then(
      (value) => setResult({ state: "ready", value }),
      (error: unknown) => setResult({ state: "failed", error }),
    );
  }, [load]);
  useEffect(reload, [reload]);
  return [result, reload];
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function RecoveryScreen() {
  const t = useT();
  const [overview, reload] = useLoad(recoveryApi.overview);
  const [starting, setStarting] = useState<"safe" | "normal" | null>(null);

  const start = (mode: "safe" | "normal") => {
    setStarting(mode);
    // On success the app restarts and this window goes away.
    recoveryApi.start(mode === "safe").catch((e: unknown) => {
      setStarting(null);
      toast("error", t("recovery.startFailed"), message(e));
    });
  };

  return (
    <main className="recovery">
      <header className="recovery-head">
        <Headline overview={overview} />
        <div className="recovery-actions">
          <Button variant="primary" icon={ShieldCheck} autoFocus onClick={() => start("safe")} busy={starting === "safe"} disabled={starting !== null}>
            {t("recovery.startSafely")}
          </Button>
          <Button icon={Play} onClick={() => start("normal")} busy={starting === "normal"} disabled={starting !== null}>
            {t("recovery.startNormally")}
          </Button>
        </div>
        <p className="muted">{t("recovery.startSafelyHint")}</p>
      </header>
      {overview.state === "failed" && <ErrorState compact error={overview.error} title={t("recovery.loadFailed")} onRetry={reload} />}
      {overview.state === "ready" && overview.value.can_restore && <UnfinishedRestoreSection />}
      <LogSection />
      <BackupsSection canRestore={overview.state === "ready" && overview.value.can_restore} />
      <LayoutSection asked={overview.state === "ready" && overview.value.layout_reset_asked} />
      {overview.state === "ready" && (
        <footer className="recovery-foot muted selectable">
          {t("recovery.versionAndFolder", { version: overview.value.app_version, folder: overview.value.data_dir })}
        </footer>
      )}
    </main>
  );
}

function Headline({ overview }: { overview: Loaded<RecoveryOverview> }) {
  const t = useT();
  if (overview.state === "loading") return <Skeleton lines={3} />;
  const failed = overview.state === "ready" ? overview.value.failed_starts : 0;
  const reason = overview.state === "ready" ? overview.value.reason : null;
  if (failed === 0) {
    return (
      <>
        <h1>{t("recovery.titleOpened")}</h1>
        <p>{t("recovery.introOpened")}</p>
      </>
    );
  }
  return (
    <>
      <h1>{t("recovery.titleFailed")}</h1>
      <p>{plural("recovery.introFailed", failed)}</p>
      {reason ? (
        <div className="recovery-reason">
          <strong>{t("recovery.reason")}</strong>
          <p className="selectable">{reason}</p>
        </div>
      ) : (
        <p className="muted">{t("recovery.noReason")}</p>
      )}
    </>
  );
}

function Block({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="recovery-block">
      <div className="recovery-block-head">
        <h2>{title}</h2>
        {actions}
      </div>
      {children}
    </section>
  );
}

function openFolder(folder: "logs" | "data", failed: string) {
  recoveryApi.openFolder(folder).catch((e: unknown) => toast("error", failed, message(e)));
}

function LogSection() {
  const t = useT();
  const [log, reload] = useLoad(recoveryApi.log);
  const tail = log.state === "ready" ? log.value : null;
  return (
    <Block
      title={t("recovery.log")}
      actions={
        <div className="recovery-actions">
          {tail && (
            <Button size="sm" variant="ghost" icon={Copy} onClick={() => void copyText(tail.text)}>
              {t("recovery.copyLog")}
            </Button>
          )}
          <Button size="sm" variant="ghost" icon={FolderOpen} onClick={() => openFolder("logs", t("recovery.folderFailed"))}>
            {t("recovery.openFolder")}
          </Button>
        </div>
      }
    >
      {log.state === "failed" ? (
        <ErrorState compact error={log.error} title={t("recovery.logFailed")} onRetry={reload} />
      ) : log.state === "loading" ? (
        <Skeleton lines={2} />
      ) : !tail ? (
        <EmptyState compact icon={ScrollText} title={t("recovery.noLog")} />
      ) : (
        <details className="recovery-log">
          <summary>{t("recovery.showLog", { file: tail.file_name })}</summary>
          {tail.truncated && <p className="muted">{t("recovery.logCut")}</p>}
          {/* Focusable so that the keyboard can scroll it. */}
          <pre className="selectable" tabIndex={0} aria-label={t("recovery.log")}>
            {tail.text}
          </pre>
        </details>
      )}
    </Block>
  );
}

function BackupsSection({ canRestore }: { canRestore: boolean }) {
  const t = useT();
  const [chosen, setChosen] = useState<BackupEntry | null>(null);
  const [all, setAll] = useState(false);
  const [backups, reload] = useLoad(recoveryApi.backups);
  const list = backups.state === "ready" ? backups.value : [];
  return (
    <Block
      title={t("recovery.backups")}
      actions={
        <Button size="sm" variant="ghost" icon={FolderOpen} onClick={() => openFolder("data", t("recovery.folderFailed"))}>
          {t("recovery.openFolder")}
        </Button>
      }
    >
      {backups.state === "failed" ? (
        <ErrorState compact error={backups.error} title={t("recovery.backupsFailed")} onRetry={reload} />
      ) : backups.state === "loading" ? (
        <Skeleton lines={2} />
      ) : list.length === 0 ? (
        <EmptyState compact icon={Archive} title={t("recovery.noBackups")} />
      ) : (
        <>
          <ul className="recovery-list">
            {(all ? list : list.slice(0, BACKUPS_SHOWN)).map((b) => (
              <li key={b.path}>
                <span>{formatDateTime(b.created_at)}</span>
                <span className="muted">{BACKUP_KIND[b.kind].label}</span>
                <span className="muted">{formatBytes(b.size_bytes)}</span>
                {canRestore && (
                  <Button size="sm" onClick={() => setChosen(b)}>
                    {t("recovery.bringBack")}
                  </Button>
                )}
              </li>
            ))}
          </ul>
          {!all && list.length > BACKUPS_SHOWN && (
            <div>
              <Button size="sm" variant="ghost" onClick={() => setAll(true)}>
                {plural("recovery.moreBackups", list.length - BACKUPS_SHOWN)}
              </Button>
            </div>
          )}
          <p className="muted">{t(canRestore ? "recovery.howToBringBack" : "recovery.howToRestore")}</p>
          {chosen && <BringBackDialog backup={chosen} onClose={() => setChosen(null)} />}
        </>
      )}
    </Block>
  );
}

/**
 * A restore that was being put in place although it is not the one chosen last stops every start.
 * The owner can put back the data that was there before; nothing is deleted.
 */
function UnfinishedRestoreSection() {
  const t = useT();
  const [found, reload] = useLoad<UnfinishedRestore | null>(recoveryApi.unfinishedRestore);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  if (found.state === "loading") return null;
  if (found.state === "failed") return <ErrorState compact error={found.error} title={t("recovery.unfinishedFailed")} onRetry={reload} />;
  const unfinished = found.value;
  if (!unfinished) return null;

  const undo = async () => {
    setBusy(true);
    try {
      await recoveryApi.undoUnfinishedRestore(unfinished.confirmation_token);
      setDone(true);
    } catch (e) {
      toast("error", t("recovery.undoFailed"), message(e));
      // The token is used up by every attempt: fetch a new one.
      reload();
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  return (
    <Block
      title={t("recovery.unfinishedTitle")}
      actions={
        <Button size="sm" icon={Undo2} onClick={() => setConfirming(true)} disabled={done}>
          {t("recovery.undoUnfinished")}
        </Button>
      }
    >
      {done ? (
        <p role="status">{t("recovery.undoDone")}</p>
      ) : (
        <>
          <p>{t("recovery.unfinishedBody", { date: formatDateTime(unfinished.backup_created_at) })}</p>
          <p className="muted">{t("recovery.unfinishedKept")}</p>
        </>
      )}
      <ConfirmDialog open={confirming} onClose={() => setConfirming(false)} onConfirm={() => void undo()} title={t("recovery.undoTitle")} confirmLabel={t("recovery.undoUnfinished")} busy={busy}>
        <p>{t("recovery.undoBody")}</p>
        <p className="muted">{t("recovery.unfinishedKept")}</p>
      </ConfirmDialog>
    </Block>
  );
}

function LayoutSection({ asked }: { asked: boolean }) {
  const t = useT();
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  const reset = async () => {
    setBusy(true);
    try {
      await recoveryApi.resetLayout();
      clearStoredLayout(window.localStorage);
      setDone(true);
    } catch (e) {
      toast("error", t("recovery.resetFailed"), message(e));
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  return (
    <Block
      title={t("recovery.layout")}
      actions={
        <Button size="sm" icon={LayoutDashboard} onClick={() => setConfirming(true)} disabled={done || asked}>
          {t("recovery.resetLayout")}
        </Button>
      }
    >
      <p className="muted" role="status">
        {done || asked ? t("recovery.layoutReset") : t("recovery.layoutHint")}
      </p>
      <ConfirmDialog open={confirming} onClose={() => setConfirming(false)} onConfirm={() => void reset()} title={t("recovery.resetTitle")} confirmLabel={t("recovery.resetLayout")} busy={busy}>
        <p>{t("recovery.resetBody")}</p>
      </ConfirmDialog>
    </Block>
  );
}
