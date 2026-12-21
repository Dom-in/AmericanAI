import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCcw } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Badge, Button, Panel, Skeleton, Status, Switch } from "@/components/ui";
import type { RunSummary } from "@/lib/api";
import { taskTitle } from "@/lib/backendText";
import { undoApi, type FileChange, type RestoreRecord } from "@/lib/api-undo";
import { formatDateTime, formatRelative } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { CHANGE_TONE, UNDO_KEY, canRestore, changeLabel, noDiffText, restoreSummaryText, shownDiff, shownPath, summarizeRestore } from "@/lib/undo";
import { RestoreResult } from "./RestoreResult";

/** What to restore: one file or the whole run, and whether to overwrite files changed since. */
type Target = { file: FileChange | null; force: boolean };

export function RunChangesPanel({ runId, summary }: { runId: string; summary?: RunSummary }) {
  const client = useQueryClient();
  const changes = useQuery({ queryKey: [...UNDO_KEY, "changes", runId], queryFn: () => undoApi.changes(runId) });
  const [target, setTarget] = useState<Target | null>(null);
  const [result, setResult] = useState<RestoreRecord[] | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: UNDO_KEY });

  const restore = useMutation({
    mutationFn: (x: Target) => (x.file ? undoApi.restoreFile(runId, x.file.file.path, x.force).then((r) => [r]) : undoApi.restoreRun(runId, x.force)),
    onSuccess: (records) => {
      setTarget(null);
      setResult(records);
      const summary = summarizeRestore(records);
      toast(summary.tone === "ok" ? "success" : "info", t("undo.restoreDone"), restoreSummaryText(summary));
      refresh();
    },
    onError: (e) => toast("error", t("undo.restoreFailed"), failText(e)),
  });
  const keep = useMutation({
    mutationFn: (kept: boolean) => undoApi.setKept(runId, kept),
    onSuccess: refresh,
    onError: (e) => toast("error", t("undo.keepFailed"), failText(e)),
  });

  if (changes.error) return <LoadProblem error={changes.error} title={t("undo.changesFailed")} onRetry={() => void changes.refetch()} />;
  if (changes.isPending)
    return (
      <Panel>
        <Skeleton lines={4} />
      </Panel>
    );
  const { run, files } = changes.data;
  const restorable = files.filter(canRestore);

  return (
    <Panel
      title={taskTitle(summary?.task_title) ?? t("undo.runTitle", { when: formatRelative(run.created_at) })}
      actions={
        <>
          <Switch label={t("undo.keepSnapshots")} checked={run.kept} disabled={keep.isPending} onChange={(v) => keep.mutate(v)} />
          <Button size="sm" variant="primary" icon={RotateCcw} why={restorable.length === 0 && t("whyOff.nothingToRestore")} onClick={() => setTarget({ file: null, force: false })}>
            {t("undo.restoreRun")}
          </Button>
        </>
      }
    >
      <p className="muted">
        <Link to={`/employees/${run.employee_id}`}>{summary?.employee_name ?? t("undo.viewEmployee")}</Link> · <span title={formatDateTime(run.created_at)}>{formatRelative(run.created_at)}</span> · {plural("undo.files", files.length)} · <Link to={`/agents/${run.run_id}`}>{t("undo.viewRun")}</Link>
      </p>
      {result && <RestoreResult records={result} onForce={(file) => setTarget({ file, force: true })} files={files} onDismiss={() => setResult(null)} />}
      <ul className="plain-list undo-files">
        {files.map((f) => (
          <li key={f.file.path} className="stack">
            <div className="file-line">
              <Badge tone={CHANGE_TONE[f.kind]}>{changeLabel(f.kind)}</Badge>
              <span className="mono selectable">{shownPath(f.file.rel_path)}</span>
              {f.file.restored_at && <Status tone="ok">{t("undo.restoredWhen", { when: formatRelative(f.file.restored_at) })}</Status>}
              {canRestore(f) && (
                <Button size="sm" variant="ghost" icon={RotateCcw} onClick={() => setTarget({ file: f, force: false })}>
                  {t("undo.restoreFile")}
                </Button>
              )}
            </div>
            <DiffView change={f} />
          </li>
        ))}
      </ul>
      <ConfirmDialog
        open={!!target}
        onClose={() => setTarget(null)}
        onConfirm={() => target && restore.mutate(target)}
        title={target?.file ? t("undo.confirmFileTitle") : t("undo.confirmRunTitle")}
        confirmLabel={target?.force ? t("undo.overwrite") : t("undo.restore")}
        danger={!!target?.force}
        busy={restore.isPending}
      >
        <p>{target?.file ? t("undo.confirmFileBody", { path: shownPath(target.file.file.rel_path) }) : plural("undo.confirmRunBody", restorable.length)}</p>
        <p className="muted">{target?.force ? t("undo.forceBody") : t("undo.safeBody")}</p>
      </ConfirmDialog>
    </Panel>
  );
}

function DiffView({ change }: { change: FileChange }) {
  const d = change.diff;
  if (d.kind === "text") {
    if (!d.unified) return null;
    return (
      <details>
        <summary>{t("undo.showDiff")}</summary>
        <pre className="undo-diff mono selectable">{shownDiff(d.unified)}</pre>
      </details>
    );
  }
  return <p className="faint">{noDiffText(d.reason)}</p>;
}
