import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Badge, Button, Field, Skeleton, Status, Switch } from "@/components/ui";
import { rewindApi, type RewindOutcome } from "@/lib/api-rewind";
import { queryKeys } from "@/lib/events";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { ACTION_TONE, REWIND_KEY, actionLabel, sideEffectLabel } from "@/lib/rewind";
import { UNDO_KEY, restoreSummaryText, shownPath, summarizeRestore } from "@/lib/undo";
import { humanize } from "@/lib/format";

/**
 * Confirm a rewind of a run to after `step`: shows which workspace files go
 * back, which actions outside the workspace are NOT undone, and takes an
 * optional new instruction. Only a signed-in person can confirm (the backend
 * checks); the result is audited.
 */
export function RewindDialog({ runId, step, onClose }: { runId: string; step: number; onClose: () => void }) {
  const client = useQueryClient();
  const preview = useQuery({ queryKey: [...REWIND_KEY, "preview", runId, step], queryFn: () => rewindApi.preview(runId, step) });
  const [instruction, setInstruction] = useState("");
  const [force, setForce] = useState(false);
  const [resume, setResume] = useState(true);

  const rewind = useMutation({
    mutationFn: () => rewindApi.rewind({ run_id: runId, to_step: step, instruction: instruction.trim() || null, force, resume: resume && !preview.data?.continue_blocker }),
    onSuccess: (outcome: RewindOutcome) => {
      const files = restoreSummaryText(summarizeRestore(outcome.files));
      const outside = outcome.not_undone.length ? ` · ${plural("rewind.notUndoneCount", outcome.not_undone.length)}` : "";
      toast("success", outcome.resumed ? t("rewind.doneContinued", { step: outcome.to_step }) : t("rewind.done", { step: outcome.to_step }), `${files}${outside}`);
      if (outcome.resume_error) toast("info", t("rewind.notContinued", { reason: outcome.resume_error }));
      void client.invalidateQueries({ queryKey: queryKeys.run(runId) });
      void client.invalidateQueries({ queryKey: REWIND_KEY });
      void client.invalidateQueries({ queryKey: UNDO_KEY });
      onClose();
    },
    onError: (e) => toast("error", t("rewind.failed"), failText(e)),
  });

  const p = preview.data;
  const needsForce = !!p && p.conflicts > 0;
  return (
    <Dialog
      open
      onClose={onClose}
      title={step === 0 ? t("rewind.titleStart") : t("rewind.title", { step })}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} data-autofocus>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" onClick={() => rewind.mutate()} busy={rewind.isPending} disabled={!p || (needsForce && !force)}>
            {force ? t("rewind.confirmOverwrite") : t("rewind.confirm")}
          </Button>
        </>
      }
    >
      {preview.error && <LoadProblem error={preview.error} title={t("rewind.previewFailed")} onRetry={() => void preview.refetch()} />}
      {preview.isPending && <Skeleton lines={4} />}
      {p && (
        <div className="stack">
          <p>{t("rewind.intro", { step, total: p.from_step })}</p>
          <p className="muted">{plural("rewind.messages", p.messages)}</p>

          <h3 className="rewind-heading">{t("rewind.filesTitle")}</h3>
          {p.files.filter((f) => f.action !== "keep").length === 0 ? (
            <p className="muted">{t("rewind.noFiles")}</p>
          ) : (
            <ul className="plain-list">
              {p.files
                .filter((f) => f.action !== "keep")
                .map((f) => (
                  <li key={f.file.path} className="file-line">
                    <Badge tone={ACTION_TONE[f.action]}>{actionLabel(f.action)}</Badge>
                    <span className="mono selectable" title={f.file.path}>{shownPath(f.file.rel_path)}</span>
                    {f.conflict && <Status tone="warn">{t("rewind.conflict")}</Status>}
                    {f.target.state === "unknown" && <span className="faint selectable">{f.target.reason}</span>}
                  </li>
                ))}
            </ul>
          )}

          <h3 className="rewind-heading">{t("rewind.notUndoneTitle")}</h3>
          {p.not_undone.length === 0 ? (
            <p className="muted">{t("rewind.notUndoneNone")}</p>
          ) : (
            <div className="note note-warn" role="note">
              <div className="stack">
                <p>{t("rewind.notUndoneBody")}</p>
                <ul className="plain-list">
                  {p.not_undone.map((x) => (
                    <li key={x.call_id} className="file-line">
                      <Badge tone="warn">{sideEffectLabel(x.kind)}</Badge>
                      <span className="mono">{x.tool}</span>
                      <span className="faint">{humanize(x.status)}</span>
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          )}

          <Field label={t("rewind.instruction")} hint={t("rewind.instructionHint")} optional>
            {(fp) => <textarea className="textarea" rows={3} value={instruction} onChange={(e) => setInstruction(e.target.value)} {...fp} />}
          </Field>
          {needsForce && (
            <>
              <Switch label={t("rewind.force")} checked={force} onChange={setForce} />
              <p className="muted">{plural("rewind.forceBody", p.conflicts)}</p>
            </>
          )}
          {p.continue_blocker ? <p className="muted">{t("rewind.cannotContinue", { reason: p.continue_blocker })}</p> : <Switch label={t("rewind.resume")} checked={resume} onChange={setResume} />}
        </div>
      )}
    </Dialog>
  );
}
