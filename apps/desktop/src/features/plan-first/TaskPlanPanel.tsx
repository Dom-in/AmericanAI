/**
 * Plan-first on the task screen, when there is something to say: whether the task needs an approved plan, the
 * plan waiting for a decision (Approve, Request changes, Edit), and the plan
 * that was approved. Deciding uses the normal approval commands.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Pencil, Undo2 } from "lucide-react";
import { useState } from "react";
import { Button, ErrorState, Field, Panel } from "@/components/ui";
import { api, type ApprovalRequest, type TaskId } from "@/lib/api";
import { planFirstApi, type TaskPlanFirst } from "@/lib/api-plan-first";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useApprovalsPending, useTask } from "@/lib/queries";
import { isOpenTask } from "@/lib/work";
import { OwnerNoteComments } from "@/features/passage-comments/OwnerNoteComments";
import { PassageComments } from "@/features/passage-comments/PassageComments";
import { leftDenyOnly } from "@/features/reviews/ApprovalCard";
import { describeMode, planParts, planText } from "./logic";
import "./plan-first.css";

type Mode = "view" | "changes" | "edit";

export interface TaskPlanBodyProps {
  info: TaskPlanFirst;
  pending: ApprovalRequest | null;
  busy?: boolean;
  /** Why the plan can only be denied: its employee is retired or suspended. */
  denyOnly?: string | null;
  /** Denies the plan without a note. */
  onDeny?: () => void;
  onApprove: (edited: string | null) => void;
  onRequestChanges: (note: string) => void;
  /** Sends the comments on the waiting plan as its change request; rejects when that failed. */
  onSendComments: (note: string) => Promise<unknown>;
  /** The task whose employee can still read a note about the approved plan, or null. */
  noteTask: TaskId | null;
}

export function TaskPlanBody({ info, pending, busy, denyOnly, onDeny, onApprove, onRequestChanges, onSendComments, noteTask }: TaskPlanBodyProps) {
  const [mode, setMode] = useState<Mode>("view");
  const [note, setNote] = useState("");
  const [draft, setDraft] = useState(() => (pending ? planText(pending.arguments) : ""));
  const effective = describeMode(info.effective);
  const approved = [...info.plans].reverse().find((p) => p.approved_text)?.approved_text ?? null;
  const parts = pending ? planParts(pending.arguments) : null;
  return (
    <div className="plan-first">
      <p className={info.required && !info.approved ? "tone-warn" : "muted"}>
        {info.required ? (info.approved ? t("planFirst.statusApproved") : t("planFirst.statusRequired")) : t("planFirst.statusNotRequired")} · {t(effective.key, effective.params)}
      </p>
      {parts && pending && (
        <section className="plan-first-pending" aria-label={t("planFirst.pendingTitle")}>
          <h3 className="plan-first-subtitle">{t("planFirst.pendingTitle")}</h3>
          <p className="muted">{t("planFirst.untrusted")}</p>
          <PassageComments
            id={`plan:${pending.id}`}
            title={t("passageComments.planTitle")}
            passages={[parts.summary, ...parts.steps, parts.files.join(", "), parts.tools.join(", "), parts.risks]}
            onSend={onSendComments}
            hint={t("passageComments.pendingHint")}
            disabled={busy || Boolean(denyOnly) || mode !== "view"}
          >
            {parts.summary && <p className="prose selectable">{parts.summary}</p>}
            {parts.steps.length > 0 && (
              <ol className="plan-first-steps selectable">
                {parts.steps.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ol>
            )}
            {parts.files.length > 0 && <p className="selectable"><span className="muted">{t("planFirst.files")}</span> <span className="mono">{parts.files.join(", ")}</span></p>}
            {parts.tools.length > 0 && <p className="selectable"><span className="muted">{t("planFirst.tools")}</span> <span className="mono">{parts.tools.join(", ")}</span></p>}
            {parts.risks && <p className="selectable"><span className="muted">{t("planFirst.risks")}</span> {parts.risks}</p>}
          </PassageComments>
          {mode === "changes" && (
            <Field label={t("planFirst.changesLabel")} hint={t("planFirst.changesHint")}>
              {(p) => <textarea className="textarea" rows={3} value={note} onChange={(e) => setNote(e.target.value)} {...p} />}
            </Field>
          )}
          {mode === "edit" && (
            <Field label={t("planFirst.editLabel")} hint={t("planFirst.editHint")}>
              {(p) => <textarea className="textarea" rows={8} value={draft} onChange={(e) => setDraft(e.target.value)} {...p} />}
            </Field>
          )}
          {denyOnly && <p>{denyOnly}</p>}
          <div className="plan-first-actions">
            {denyOnly && (
              <Button busy={busy} onClick={onDeny}>
                {t("reviews.deny")}
              </Button>
            )}
            {!denyOnly && mode === "view" && (
              <>
                <Button variant="primary" icon={Check} busy={busy} onClick={() => onApprove(null)}>
                  {t("planFirst.approve")}
                </Button>
                <Button icon={Undo2} disabled={busy} onClick={() => setMode("changes")}>
                  {t("planFirst.requestChanges")}
                </Button>
                <Button icon={Pencil} disabled={busy} onClick={() => setMode("edit")}>
                  {t("planFirst.edit")}
                </Button>
              </>
            )}
            {!denyOnly && mode === "changes" && (
              <Button variant="primary" busy={busy} why={!note.trim() && t("whyOff.write")} onClick={() => onRequestChanges(note.trim())}>
                {t("planFirst.sendChanges")}
              </Button>
            )}
            {!denyOnly && mode === "edit" && (
              <Button variant="primary" icon={Check} busy={busy} why={!draft.trim() && t("whyOff.write")} onClick={() => onApprove(draft.trim())}>
                {t("planFirst.approveEdited")}
              </Button>
            )}
            {!denyOnly && mode !== "view" && (
              <Button variant="ghost" disabled={busy} onClick={() => setMode("view")}>
                {t("planFirst.cancel")}
              </Button>
            )}
          </div>
        </section>
      )}
      {!pending && approved && (
        <section aria-label={t("planFirst.approvedTitle")}>
          <h3 className="plan-first-subtitle">{t("planFirst.approvedTitle")}</h3>
          {noteTask ? (
            <OwnerNoteComments id={`approved-plan:${noteTask}`} title={t("planFirst.approvedTitle")} passages={approved.split("\n")} runId={null} taskId={noteTask}>
              <pre className="code-plain selectable">{approved}</pre>
            </OwnerNoteComments>
          ) : (
            <pre className="code-plain selectable">{approved}</pre>
          )}
        </section>
      )}
    </div>
  );
}

export function TaskPlanPanel({ taskId, pending }: { taskId: TaskId; pending: ApprovalRequest | null }) {
  const client = useQueryClient();
  const task = useTask(taskId).data?.detail.task;
  // With its employee, who may have left meanwhile.
  const waiting = useApprovalsPending(task?.company ?? null).data?.find((v) => v.request.id === pending?.id);
  const info = useQuery({ queryKey: ["plan-first", "for-task", taskId], queryFn: () => planFirstApi.forTask(taskId) });
  const refresh = () => {
    void client.invalidateQueries({ queryKey: ["plan-first"] });
    void client.invalidateQueries({ queryKey: queryKeys.tasks });
    void client.invalidateQueries({ queryKey: queryKeys.work });
  };
  const decide = useMutation({
    mutationFn: async (d: { approve: true; edited: string | null } | { approve: false; note: string }) => {
      if (!pending) return;
      if (d.approve) {
        if (d.edited !== null) await planFirstApi.edit(pending.id, d.edited);
        await api.approvalApprove(pending.id, null);
      } else {
        await api.approvalReject(pending.id, d.note || null);
      }
    },
    onSuccess: refresh,
  });
  if (!info.data) return info.error ? <ErrorState error={info.error} title={t("planFirst.loadFailed")} onRetry={() => void info.refetch()} /> : null;
  // The option itself is under "History and more" on the task page.
  if (!info.data.required && !pending && info.data.plans.length === 0) return null;
  return (
    <Panel title={t("planFirst.title")}>
      {decide.error && <ErrorState error={decide.error} title={t("planFirst.decideFailed")} />}
      <TaskPlanBody
        key={pending?.id ?? "none"}
        info={info.data}
        pending={pending}
        busy={decide.isPending}
        denyOnly={waiting?.left ? leftDenyOnly(waiting.left, waiting.employee_name) : null}
        onDeny={() => decide.mutate({ approve: false, note: "" })}
        onApprove={(edited) => decide.mutate({ approve: true, edited })}
        onRequestChanges={(note) => decide.mutate({ approve: false, note })}
        // Failures show in this panel (decide.error); the comments are then kept.
        onSendComments={(note) => decide.mutateAsync({ approve: false, note })}
        // The same rule as the task's notes panel: open, with someone to read it.
        noteTask={task && isOpenTask(task.status) && task.assignee !== null ? taskId : null}
      />
    </Panel>
  );
}
