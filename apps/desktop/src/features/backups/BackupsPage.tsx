import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Archive, Copy, FolderOutput, Lock, RotateCcw, ShieldCheck } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Field, IconButton, Page, Panel, Skeleton, Status } from "@/components/ui";
import { backupsApi, type BackupEntry, type BackupStatus } from "@/lib/api-backups";
import { ATTEMPT_STATUS, BACKUP_KIND, archivePathProblem, replacedLabel, secretLabel } from "@/lib/backups";
import { copyText } from "@/lib/clipboard";
import { queryKeys } from "@/lib/events";
import { formatBytes, formatDateTime, formatRelative } from "@/lib/format";
import { useBackupHistory, useBackupList, useBackupStatus } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { CreateBackupDialog } from "./CreateBackupDialog";
import { ExportDialog } from "./ExportDialog";
import { RestoreDialog, type RestoreSource } from "./RestoreDialog";
import { t, formatList } from "@/lib/i18n";

export function BackupsPage() {
  const status = useBackupStatus();
  const [creating, setCreating] = useState(false);
  const [exporting, setExporting] = useState<BackupEntry | null>(null);
  const [restoring, setRestoring] = useState<RestoreSource | null>(null);
  const s = status.data;

  return (
    <Page
      wide
      title={t("backups.title")}
      description={t("backups.description")}
      actions={
        <Button variant="primary" icon={Archive} onClick={() => setCreating(true)} disabled={!s || s.running !== null}>
          {t("backups.backUpNow")}
        </Button>
      }
    >
      {status.error && <ErrorState error={status.error} title={t("backups.notAvailable")} onRetry={() => void status.refetch()} />}
      {status.isPending ? <Skeleton lines={3} /> : s && <StatusPanels status={s} />}
      <BackupList onExport={setExporting} onRestore={(b) => setRestoring({ path: b.path, encrypted: b.encrypted })} />
      <RestoreFromFile onRestore={(path) => setRestoring({ path, encrypted: null })} />
      <History />
      {s && (
        <Panel title={t("backups.whereKept")}>
          <dl className="dl">
            <dt>{t("backups.yourBackups")}</dt>
            <dd>
              <PathValue path={s.backups_dir} />
            </dd>
            <dt>{t("backups.safetyCopies")}</dt>
            <dd>
              <PathValue path={s.safety_dir} />
            </dd>
          </dl>
          <p className="muted">{t("backups.bothInside")}</p>
        </Panel>
      )}
      {s && <CreateBackupDialog open={creating} onClose={() => setCreating(false)} minPassphraseChars={s.min_passphrase_chars} />}
      <ExportDialog backup={exporting} onClose={() => setExporting(null)} />
      <RestoreDialog source={restoring} onClose={() => setRestoring(null)} />
    </Page>
  );
}

/** Startup notices, a restore waiting for a restart, and the restore applied at this start. */
function StatusPanels({ status }: { status: BackupStatus }) {
  const client = useQueryClient();
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.backups });
  const cancelStaged = useMutation({
    mutationFn: backupsApi.cancelStaged,
    onSuccess: () => {
      setConfirmCancel(false);
      toast("success", t("backups.restoreCancelled"), t("backups.dataNotChanged"));
      refresh();
    },
    onError: (e) => toast("error", t("backups.cancelRestoreFailed"), e.message),
  });
  const restart = useMutation({
    mutationFn: backupsApi.restart,
    onError: (e) => toast("error", t("backups.restartFailed"), `${e.message} ${t("backups.restartYourself")}`),
  });
  const discard = useMutation({
    mutationFn: backupsApi.discardPrevious,
    onSuccess: () => {
      setConfirmDiscard(false);
      toast("success", t("backups.replacedDeleted"));
      refresh();
    },
    onError: (e) => toast("error", t("backups.replacedDeleteFailed"), e.message),
  });
  const pending = status.pending_restore;
  const applied = status.applied_restore;
  const pre = status.startup.pre_migration_backup;

  return (
    <>
      {status.startup.notices.length > 0 && (
        <Panel title={t("backups.atStartup")}>
          <ul className="plain-list selectable">
            {status.startup.notices.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        </Panel>
      )}
      {pending && (
        <Panel
          title={t("backups.restoreWaiting")}
          actions={
            <>
              <Button size="sm" variant="ghost" onClick={() => setConfirmCancel(true)} disabled={pending.state !== "staged"}>
                {t("backups.cancelRestore")}
              </Button>
              <Button size="sm" variant="primary" icon={RotateCcw} onClick={() => restart.mutate()} busy={restart.isPending}>
                {t("backups.restartNow")}
              </Button>
            </>
          }
        >
          <p>
            {t("backups.preparedText", { when: formatRelative(pending.staged_at), date: formatDateTime(pending.backup_created_at), what: formatList(pending.items.map((i) => replacedLabel(i.label))) })}
          </p>
        </Panel>
      )}
      {applied && (
        <Panel
          title={t("backups.restoredAtStart")}
          actions={
            applied.previous_state_dirs.length > 0 && (
              <Button size="sm" variant="danger-quiet" onClick={() => setConfirmDiscard(true)}>
                {t("backups.deleteReplaced")}
              </Button>
            )
          }
        >
          <div className="stack">
            <p>
              {t("backups.appliedText", { date: formatDateTime(applied.backup_created_at), what: formatList(applied.replaced.map(replacedLabel)), when: formatRelative(applied.applied_at) })}
            </p>
            {applied.previous_state_dirs.length > 0 ? (
              <p className="muted">{t("backups.keptOnDisk")}</p>
            ) : (
              <p className="muted">{t("backups.replacedWasDeleted")}</p>
            )}
            {applied.secret_refs.length > 0 && (
              <p className="note note-warn">
                <Lock size={13} aria-hidden />
                <span>{t("backups.restoredKeys", { keys: applied.secret_refs.map(secretLabel).join(", ") })}</span>
              </p>
            )}
          </div>
        </Panel>
      )}
      {pre && (
        <p className="note note-accent">
          <ShieldCheck size={13} aria-hidden />
          <span>{t("backups.preMigration", { path: pre.path })}</span>
        </p>
      )}
      <ConfirmDialog open={confirmCancel} onClose={() => setConfirmCancel(false)} onConfirm={() => cancelStaged.mutate()} title={t("backups.cancelRestoreTitle")} confirmLabel={t("backups.cancelRestore")} busy={cancelStaged.isPending}>
        <p>{t("backups.cancelRestoreBody")}</p>
      </ConfirmDialog>
      <ConfirmDialog open={confirmDiscard} onClose={() => setConfirmDiscard(false)} onConfirm={() => discard.mutate()} title={t("backups.deleteReplacedTitle")} confirmLabel={t("common.delete")} danger busy={discard.isPending}>
        <p>{t("backups.deleteReplacedBody")}</p>
      </ConfirmDialog>
    </>
  );
}

function BackupList({ onExport, onRestore }: { onExport: (b: BackupEntry) => void; onRestore: (b: BackupEntry) => void }) {
  const list = useBackupList();
  const backups = list.data ?? [];
  return (
    <Panel title={t("backups.onThisComputer")} flush>
      {list.error ? (
        <ErrorState error={list.error} title={t("backups.listFailed")} onRetry={() => void list.refetch()} />
      ) : list.isPending ? (
        <Skeleton lines={4} />
      ) : backups.length === 0 ? (
        <EmptyState icon={Archive} title={t("backups.noneYet")}>
          <p>{t("backups.noneYetBody")}</p>
        </EmptyState>
      ) : (
        <div className="table-wrap">
          <table aria-label={t("backups.onThisComputer")} className="table">
            <thead>
              <tr>
                <th scope="col">{t("backups.col.made")}</th>
                <th scope="col">{t("backups.col.kind")}</th>
                <th scope="col" className="num">{t("backups.col.size")}</th>
                <th scope="col">{t("backups.col.protection")}</th>
                <th scope="col">{t("backups.col.verified")}</th>
                <th scope="col">{t("backups.col.file")}</th>
                <th scope="col" aria-label={t("backups.col.actions")} />
              </tr>
            </thead>
            <tbody>
              {backups.map((b) => (
                <tr key={b.path}>
                  <td title={formatDateTime(b.created_at)}>{formatRelative(b.created_at)}</td>
                  <td title={BACKUP_KIND[b.kind].hint}>{BACKUP_KIND[b.kind].label}</td>
                  <td className="num">{formatBytes(b.size_bytes)}</td>
                  <td>{b.encrypted ? <Badge tone="accent">{t("backups.encrypted")}</Badge> : <span className="muted">{t("backups.notEncrypted")}</span>}</td>
                  <td>{b.verified_at ? <Status tone="ok">{formatRelative(b.verified_at)}</Status> : <Status tone="warn">{t("backups.never")}</Status>}</td>
                  <td className="mono selectable truncate" title={b.path}>
                    {b.file_name}
                  </td>
                  <td>
                    <div className="row-actions">
                      <Button size="sm" variant="ghost" icon={FolderOutput} onClick={() => onExport(b)}>
                        {t("backups.copyToFolder")}
                      </Button>
                      <Button size="sm" variant="ghost" icon={RotateCcw} onClick={() => onRestore(b)}>
                        {t("backups.restore")}
                      </Button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}

/** A backup kept elsewhere (copied to another disk, or from another computer). */
function RestoreFromFile({ onRestore }: { onRestore: (path: string) => void }) {
  const [path, setPath] = useState("");
  const [tried, setTried] = useState(false);
  const problem = archivePathProblem(path);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!problem) onRestore(path.trim());
  };
  return (
    <Panel title={t("backups.restoreFromFile")}>
      <form className="form" onSubmit={submit} noValidate>
        <Field label={t("backups.backupFile")} error={tried ? problem : null} hint={t("backups.backupFileHint")}>
          {(p) => <input className="input mono" placeholder="D:\Backups\AmericanAI\americanai-manual-....aaibak" spellCheck={false} value={path} onChange={(e) => setPath(e.target.value)} {...p} />}
        </Field>
        <div className="toolbar">
          <Button type="submit" icon={RotateCcw}>
            {t("backups.checkAndRestore")}
          </Button>
        </div>
      </form>
    </Panel>
  );
}

function History() {
  const history = useBackupHistory();
  const rows = history.data ?? [];
  return (
    <Panel title={t("backups.recentAttempts")} flush>
      {history.error ? (
        <ErrorState error={history.error} title={t("backups.historyFailed")} />
      ) : history.isPending ? (
        <Skeleton lines={3} />
      ) : rows.length === 0 ? (
        <EmptyState compact title={t("backups.noAttempts")} />
      ) : (
        <div className="table-wrap">
          <table aria-label={t("backups.recentAttemptsLabel")} className="table">
            <thead>
              <tr>
                <th scope="col">{t("backups.col.finished")}</th>
                <th scope="col">{t("backups.col.kind")}</th>
                <th scope="col">{t("backups.col.result")}</th>
                <th scope="col" className="num">{t("backups.col.size")}</th>
                <th scope="col">{t("backups.col.details")}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.id}>
                  <td title={formatDateTime(r.finished_at)}>{formatRelative(r.finished_at)}</td>
                  <td>{BACKUP_KIND[r.kind].label}</td>
                  <td>
                    <Status tone={ATTEMPT_STATUS[r.status].tone}>{ATTEMPT_STATUS[r.status].label}</Status>
                  </td>
                  <td className="num">{r.size_bytes == null ? <span className="muted">{t("tasks.none")}</span> : formatBytes(r.size_bytes)}</td>
                  <td className="selectable truncate">{r.error ?? (r.pruned_at ? t("backups.deletedByRetention", { when: formatRelative(r.pruned_at) }) : (r.path ?? ""))}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}

function PathValue({ path }: { path: string }) {
  return (
    <span className="path-value">
      <span className="mono selectable">{path}</span>
      <IconButton icon={Copy} label={t("backups.copyPath")} size={13} onClick={() => void copyText(path, t("backups.pathCopied"))} />
    </span>
  );
}
