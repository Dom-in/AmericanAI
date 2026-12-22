import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Check, FolderKanban, Rocket, RotateCcw, Send, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useParams } from "react-router";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Page, Panel, Skeleton, Status } from "@/components/ui";
import { planningApi, type PlanningSession, type Producer, type Revision } from "@/lib/api-planning";
import { queryKeys } from "@/lib/events";
import { BackendReason } from "@/components/BackendReason";
import { backendLine } from "@/lib/backendText";
import { formatDateTime, formatRelative } from "@/lib/format";
import { SESSION_STATUS, collectAnswers, latestRevision, sessionActions } from "@/lib/planning";
import { useOrgView, usePlanningSession } from "@/lib/queries";
import { autopilotApi, DEFAULT_MAX_HIRES } from "@/lib/api-autopilot";
import { ReportView } from "@/features/autopilot/AutopilotPanel";
import type { AutopilotReport } from "@/lib/api-autopilot";
import { toast } from "@/lib/toast";
import { rich } from "@/components/RichText";
import { PlanView } from "./PlanView";
import { formatList, plural, t, useT } from "@/lib/i18n";

const draftKey = (id: string) => ["planning", "draft", id] as const;

export function PlanSessionPage() {
  const t = useT();
  const { sessionId } = useParams();
  const session = usePlanningSession(sessionId ?? null);
  const s = session.data;
  return (
    <Page
      wide
      title={s ? (latestRevision(s)?.plan.project_name ?? t("planning.plan")) : t("planning.plan")}
      description={s ? t("planning.askedUpdated", { asked: formatRelative(s.created_at), updated: formatRelative(s.updated_at) }) : undefined}
      actions={
        <Link to="/planning" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>{t("planning.allPlans")}</span>
        </Link>
      }
    >
      {session.error && <ErrorState error={session.error} title={t("planning.loadFailed")} onRetry={() => void session.refetch()} />}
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
  const t = useT();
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
            <span className="muted">{working ? t("planning.workingNote") : status.meaning}</span>
          </div>
          <p className="prose selectable">
            <span className="muted">{t("planning.objectivePrefix")} </span>
            {session.objective}
          </p>
          {session.status === "failed" && session.failure_reason && <div className="note note-warn selectable"><BackendReason text={session.failure_reason} /></div>}
          {session.approval && (
            <p className="muted">
              {t(`planning.${session.approval.decision === "approved" ? "approvedAt" : "rejectedAt"}${session.approval.reason ? "Reason" : ""}`, {
                at: formatDateTime(session.approval.at),
                revision: session.approval.revision,
                reason: session.approval.reason ?? "",
              })}
            </p>
          )}
          {session.project && (
            <div>
              <Link to={`/projects/${session.project}`} className="btn btn-secondary">
                <FolderKanban size={14} aria-hidden />
                <span>{t("planning.openProject")}</span>
              </Link>
            </div>
          )}
        </div>
      </section>
      <SessionActions session={session} revision={revision} working={working} />
      {revision ? <PlanView revision={revision} names={names} /> : <p className="muted">{t("planning.noDraftProduced")}</p>}
      {session.revisions.length > 1 && <History revisions={session.revisions} />}
    </>
  );
}

function SessionActions({ session, revision, working }: { session: PlanningSession; revision: Revision | null; working: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const allowed = sessionActions(session.status);
  const [feedback, setFeedback] = useState("");
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [confirmApprove, setConfirmApprove] = useState(false);
  const [rejecting, setRejecting] = useState(false);
  const [handingOver, setHandingOver] = useState(false);
  const [handed, setHanded] = useState<AutopilotReport | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.tasks });

  const draft = useMutation({
    mutationKey: draftKey(session.id),
    mutationFn: (kind: "revise" | "retry") => {
      if (kind === "retry") return planningApi.retry(session.id);
      const typed = revision ? collectAnswers(revision.plan, answers) : [];
      return planningApi.revise(session.id, feedback.trim() || null, typed);
    },
    onSuccess: (s) => {
      if (s.status === "failed") toast("error", t("planning.redraftFailed"), s.failure_reason ? backendLine(s.failure_reason) : undefined);
      else toast("success", t("planning.newDraftReady"), t("planning.revisionN", { number: s.revisions.length }));
    },
    onSettled: refresh,
  });
  const approve = useMutation({
    mutationFn: () => planningApi.approve(session.id),
    onSuccess: ({ report }) => {
      setConfirmApprove(false);
      toast(
        "success",
        t("planning.approvedToast"),
        t("planning.approvedToastBody", {
          tasks: plural("planning.nTasks", Object.keys(report.tasks).length),
          milestones: plural("planning.nMilestones", Object.keys(report.milestones).length),
        }),
      );
    },
    onSettled: refresh,
  });

  const handOver = useMutation({
    mutationFn: () => autopilotApi.handOver(session.id, DEFAULT_MAX_HIRES),
    onSuccess: (report) => {
      setHandingOver(false);
      setHanded(report);
      toast("success", t("autopilot.startedToast"), plural("autopilot.startedBody", report.started.length));
    },
    onSettled: refresh,
  });

  if (!revision && !allowed.retry) return null;
  const open = revision?.plan.open_questions ?? [];
  const typedAnswers = revision ? collectAnswers(revision.plan, answers) : [];
  const canSend = feedback.trim().length > 0 || typedAnswers.length > 0;
  const busy = working || approve.isPending || handOver.isPending;

  return (
    <>
      {(allowed.revise || allowed.approve || allowed.reject || allowed.retry) && (
        <Panel title={t("planning.yourReview")}>
          <div className="form">
            {allowed.revise && open.length > 0 && (
              <>
                <p className="list-label list-label-flush">{t("planning.ceoQuestions")}</p>
                {open.map((q) => (
                  <Field key={q.key} label={q.question} hint={q.answer ? t("planning.answered", { answer: q.answer }) : q.blocks.length > 0 ? plural("planning.blocksTasks", q.blocks.length) : undefined} optional>
                    {(p) => <input className="input" value={answers[q.key] ?? ""} onChange={(e) => setAnswers({ ...answers, [q.key]: e.target.value })} disabled={busy} {...p} />}
                  </Field>
                ))}
              </>
            )}
            {allowed.revise && (
              <Field label={t("planning.changesLabel")} hint={t("planning.changesHint")} optional>
                {(p) => <textarea className="textarea" rows={3} value={feedback} onChange={(e) => setFeedback(e.target.value)} disabled={busy} {...p} />}
              </Field>
            )}
            {draft.error && <ErrorState error={draft.error} title={t("planning.refused")} compact />}
            {approve.error && <ErrorState error={approve.error} title={t("planning.applyFailed")} compact />}
            {handOver.error && <ErrorState error={handOver.error} title={t("autopilot.handOverFailed")} compact />}
            <div className="toolbar">
              {allowed.reject && (
                <Button variant="danger-quiet" icon={X} onClick={() => setRejecting(true)} disabled={busy}>
                  {t("planning.reject")}
                </Button>
              )}
              <span className="toolbar-spacer" />
              {allowed.retry && (
                <Button icon={RotateCcw} onClick={() => draft.mutate("retry")} busy={working} disabled={busy}>
                  {session.status === "drafting" ? t("planning.resumeDrafting") : t("planning.tryAgain")}
                </Button>
              )}
              {allowed.revise && (
                <Button icon={Send} onClick={() => draft.mutate("revise")} busy={working} why={!canSend && t("whyOff.write")} disabled={busy}>
                  {t("planning.askRevision")}
                </Button>
              )}
              {session.status === "awaiting_approval" && (
                <Button icon={Rocket} onClick={() => setHandingOver(true)} disabled={busy} title={t("autopilot.handOverHint")}>
                  {t("autopilot.handOver")}
                </Button>
              )}
              {allowed.approve && (
                <Button variant="primary" icon={Check} onClick={() => setConfirmApprove(true)} disabled={busy}>
                  {session.status === "approved" ? t("planning.finishTasks") : t("planning.approvePlan")}
                </Button>
              )}
            </div>
          </div>
        </Panel>
      )}
      {handed && (
        <Panel>
          <ReportView report={handed} onClose={() => setHanded(null)} />
        </Panel>
      )}
      {revision && (
        <ConfirmDialog open={handingOver} onClose={() => setHandingOver(false)} onConfirm={() => handOver.mutate()} title={t("autopilot.handOverConfirmTitle")} confirmLabel={t("autopilot.handOverConfirm")} busy={handOver.isPending}>
          <p>{rich(t("autopilot.handOverConfirmBody", { hires: DEFAULT_MAX_HIRES }), { project: <strong>{revision.plan.project_name}</strong> })}</p>
        </ConfirmDialog>
      )}
      {revision && (
        <ConfirmDialog open={confirmApprove} onClose={() => setConfirmApprove(false)} onConfirm={() => approve.mutate()} title={t("planning.confirmTitle")} confirmLabel={t("planning.confirmLabel")} busy={approve.isPending}>
          <p>
            {rich(
              t("planning.confirmBody", {
                milestones: plural("planning.nMilestones", revision.plan.milestones.length),
                tasks: plural("planning.nTasks", revision.plan.tasks.length),
              }),
              { project: <strong>{revision.plan.project_name}</strong> },
            )}
          </p>
        </ConfirmDialog>
      )}
      {rejecting && <RejectDialog session={session} onClose={() => setRejecting(false)} />}
    </>
  );
}

function RejectDialog({ session, onClose }: { session: PlanningSession; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const reject = useMutation({
    mutationFn: () => planningApi.reject(session.id, reason.trim()),
    onSuccess: () => {
      toast("success", t("planning.rejectedToast"), t("planning.nothingCreated"));
      onClose();
    },
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.tasks }),
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("planning.rejectTitle")}
      description={t("planning.rejectDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="danger"
            busy={reject.isPending}
            onClick={() => {
              setSubmitted(true);
              if (reason.trim()) reject.mutate();
            }}
          >
            {t("planning.rejectPlan")}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label={t("planning.why")} error={submitted && !reason.trim() ? t("planning.whyRequired") : null}>
          {(p) => <textarea className="textarea" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} autoFocus {...p} />}
        </Field>
        {reject.error && <ErrorState error={reject.error} title={t("planning.rejectFailed")} compact />}
      </div>
    </Dialog>
  );
}

function describeProducer(p: Producer): string {
  if (p.kind === "initial_draft") return t("planning.firstDraft");
  const parts = [
    p.feedback ? t("planning.yourNotes", { feedback: p.feedback }) : null,
    p.answered.length > 0 ? plural("planning.nAnswers", p.answered.length) : null,
    p.addressed_critique ? t("planning.ownReview") : null,
  ].filter((x): x is string => x !== null);
  return parts.length > 0 ? t("planning.redraftedFor", { reasons: formatList(parts, "unit") }) : t("planning.redrafted");
}

function History({ revisions }: { revisions: Revision[] }) {
  const t = useT();
  return (
    <Panel title={t("planning.drafts")}>
      <ul className="plain-list selectable">
        {[...revisions].reverse().map((r) => (
          <li key={r.number}>
            <strong>{t("planning.revisionN", { number: r.number })}</strong> · {formatDateTime(r.created_at)} · {describeProducer(r.produced_by)}
            {r.model && <span className="muted"> · {r.model}</span>}
          </li>
        ))}
      </ul>
    </Panel>
  );
}
