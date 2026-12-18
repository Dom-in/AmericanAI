import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Check, FolderKanban, RotateCcw, Send, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useParams } from "react-router";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Page, Panel, Skeleton, Status } from "@/components/ui";
import { planningApi, type PlanningSession, type Producer, type Revision } from "@/lib/api-planning";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative, plural } from "@/lib/format";
import { SESSION_STATUS, collectAnswers, latestRevision, sessionActions } from "@/lib/planning";
import { useOrgView, usePlanningSession } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { PlanView } from "./PlanView";

const draftKey = (id: string) => ["planning", "draft", id] as const;

export function PlanSessionPage() {
  const { sessionId } = useParams();
  const session = usePlanningSession(sessionId ?? null);
  const s = session.data;
  return (
    <Page
      wide
      title={s ? (latestRevision(s)?.plan.project_name ?? "Plan") : "Plan"}
      description={s ? `Asked ${formatRelative(s.created_at)} · updated ${formatRelative(s.updated_at)}` : undefined}
      actions={
        <Link to="/planning" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>All plans</span>
        </Link>
      }
    >
      {session.error && <ErrorState error={session.error} title="This plan could not be loaded" onRetry={() => void session.refetch()} />}
      {session.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {s && <SessionBody session={s} />}
    </Page>
  );
}

function SessionBody({ session }: { session: PlanningSession }) {
  const org = useOrgView(session.company, true);
  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const revision = latestRevision(session);
  const working = useIsMutating({ mutationKey: draftKey(session.id) }) > 0;
  const status = SESSION_STATUS[session.status];
  return (
    <>
      <section className="panel">
        <div className="panel-body stack">
          <div className="task-head-marks">
            <Status tone={status.tone}>{status.label}</Status>
            <span className="muted">{working ? "The CEO is working on a new draft. You can leave this screen." : status.meaning}</span>
          </div>
          <p className="prose selectable">
            <span className="muted">Objective: </span>
            {session.objective}
          </p>
          {session.status === "failed" && session.failure_reason && <p className="note note-warn selectable">{session.failure_reason}</p>}
          {session.approval && (
            <p className="muted">
              {session.approval.decision === "approved" ? "Approved" : "Rejected"} {formatDateTime(session.approval.at)} (revision {session.approval.revision})
              {session.approval.reason && `: ${session.approval.reason}`}
            </p>
          )}
          {session.project && (
            <div>
              <Link to={`/projects/${session.project}`} className="btn btn-secondary">
                <FolderKanban size={14} aria-hidden />
                <span>Open the project</span>
              </Link>
            </div>
          )}
        </div>
      </section>
      <SessionActions session={session} revision={revision} working={working} />
      {revision ? <PlanView revision={revision} names={names} /> : <p className="muted">No draft has been produced yet.</p>}
      {session.revisions.length > 1 && <History revisions={session.revisions} />}
    </>
  );
}

function SessionActions({ session, revision, working }: { session: PlanningSession; revision: Revision | null; working: boolean }) {
  const client = useQueryClient();
  const allowed = sessionActions(session.status);
  const [feedback, setFeedback] = useState("");
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [confirmApprove, setConfirmApprove] = useState(false);
  const [rejecting, setRejecting] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.tasks });

  const draft = useMutation({
    mutationKey: draftKey(session.id),
    mutationFn: (kind: "revise" | "retry") => {
      if (kind === "retry") return planningApi.retry(session.id);
      const typed = revision ? collectAnswers(revision.plan, answers) : [];
      return planningApi.revise(session.id, feedback.trim() || null, typed);
    },
    onSuccess: (s) => {
      if (s.status === "failed") toast("error", "The CEO could not produce a new draft", s.failure_reason ?? undefined);
      else toast("success", "New draft ready", `Revision ${s.revisions.length}`);
    },
    onSettled: refresh,
  });
  const approve = useMutation({
    mutationFn: () => planningApi.approve(session.id),
    onSuccess: ({ report }) => {
      setConfirmApprove(false);
      toast("success", "Plan approved", `${plural(Object.keys(report.tasks).length, "task")} and ${plural(Object.keys(report.milestones).length, "milestone")} are in the project.`);
    },
    onSettled: refresh,
  });

  if (!revision && !allowed.retry) return null;
  const open = revision?.plan.open_questions ?? [];
  const typedAnswers = revision ? collectAnswers(revision.plan, answers) : [];
  const canSend = feedback.trim().length > 0 || typedAnswers.length > 0;
  const busy = working || approve.isPending;

  return (
    <>
      {(allowed.revise || allowed.approve || allowed.reject || allowed.retry) && (
        <Panel title="Your review">
          <div className="form">
            {allowed.revise && open.length > 0 && (
              <>
                <p className="list-label list-label-flush">The CEO's questions</p>
                {open.map((q) => (
                  <Field key={q.key} label={q.question} hint={q.answer ? `Answered: ${q.answer}` : q.blocks.length > 0 ? `Blocks ${plural(q.blocks.length, "task")} until answered.` : undefined} optional>
                    {(p) => <input className="input" value={answers[q.key] ?? ""} onChange={(e) => setAnswers({ ...answers, [q.key]: e.target.value })} disabled={busy} {...p} />}
                  </Field>
                ))}
              </>
            )}
            {allowed.revise && (
              <Field label="Changes you want" hint="The CEO redrafts the whole plan with your notes. After approval you can still edit each task." optional>
                {(p) => <textarea className="textarea" rows={3} value={feedback} onChange={(e) => setFeedback(e.target.value)} disabled={busy} {...p} />}
              </Field>
            )}
            {draft.error && <ErrorState error={draft.error} title="The request was refused" compact />}
            {approve.error && <ErrorState error={approve.error} title="The plan could not be applied" compact />}
            <div className="toolbar">
              {allowed.reject && (
                <Button variant="danger-quiet" icon={X} onClick={() => setRejecting(true)} disabled={busy}>
                  Reject
                </Button>
              )}
              <span className="toolbar-spacer" />
              {allowed.retry && (
                <Button icon={RotateCcw} onClick={() => draft.mutate("retry")} busy={working} disabled={busy}>
                  {session.status === "drafting" ? "Resume drafting" : "Try again"}
                </Button>
              )}
              {allowed.revise && (
                <Button icon={Send} onClick={() => draft.mutate("revise")} busy={working} disabled={busy || !canSend}>
                  Ask for a revision
                </Button>
              )}
              {allowed.approve && (
                <Button variant="primary" icon={Check} onClick={() => setConfirmApprove(true)} disabled={busy}>
                  {session.status === "approved" ? "Finish creating the tasks" : "Approve plan"}
                </Button>
              )}
            </div>
          </div>
        </Panel>
      )}
      {revision && (
        <ConfirmDialog open={confirmApprove} onClose={() => setConfirmApprove(false)} onConfirm={() => approve.mutate()} title="Approve this plan?" confirmLabel="Approve and create" busy={approve.isPending}>
          <p>
            This creates the project <strong>{revision.plan.project_name}</strong> with {plural(revision.plan.milestones.length, "milestone")} and {plural(revision.plan.tasks.length, "task")}. Tasks with no prerequisites become ready for
            employees to pick up.
          </p>
        </ConfirmDialog>
      )}
      {rejecting && <RejectDialog session={session} onClose={() => setRejecting(false)} />}
    </>
  );
}

function RejectDialog({ session, onClose }: { session: PlanningSession; onClose: () => void }) {
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const reject = useMutation({
    mutationFn: () => planningApi.reject(session.id, reason.trim()),
    onSuccess: () => {
      toast("success", "Plan rejected", "Nothing was created.");
      onClose();
    },
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.tasks }),
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="Reject this plan?"
      description="The session is closed and nothing is created. This cannot be undone; you can start a new objective."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="danger"
            busy={reject.isPending}
            onClick={() => {
              setSubmitted(true);
              if (reason.trim()) reject.mutate();
            }}
          >
            Reject plan
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label="Why" error={submitted && !reason.trim() ? "Say why; it is kept with the session." : null}>
          {(p) => <textarea className="textarea" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} autoFocus {...p} />}
        </Field>
        {reject.error && <ErrorState error={reject.error} title="The plan could not be rejected" compact />}
      </div>
    </Dialog>
  );
}

function describeProducer(p: Producer): string {
  if (p.kind === "initial_draft") return "First draft";
  const parts = [p.feedback ? `your notes: “${p.feedback}”` : null, p.answered.length > 0 ? plural(p.answered.length, "answer") : null, p.addressed_critique ? "its own review" : null].filter(Boolean);
  return parts.length > 0 ? `Redrafted for ${parts.join(", ")}` : "Redrafted";
}

function History({ revisions }: { revisions: Revision[] }) {
  return (
    <Panel title="Drafts">
      <ul className="plain-list selectable">
        {[...revisions].reverse().map((r) => (
          <li key={r.number}>
            <strong>Revision {r.number}</strong> · {formatDateTime(r.created_at)} · {describeProducer(r.produced_by)}
            {r.model && <span className="muted"> · {r.model}</span>}
          </li>
        ))}
      </ul>
    </Panel>
  );
}
