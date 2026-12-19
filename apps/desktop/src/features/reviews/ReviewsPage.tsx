import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ClipboardCheck, ShieldCheck } from "lucide-react";
import { useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import { Avatar, RiskMark } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Kbd, Page, Panel, Skeleton, Switch } from "@/components/ui";
import { api, type ApprovalOutcome, type ApprovalView, type TaskView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative, humanize } from "@/lib/format";
import { useApprovalsDecided, useApprovalsPending, useReviewsPending } from "@/lib/queries";
import { focusProgrammatically } from "@/lib/focusReturn";
import { toast } from "@/lib/toast";
import { prettyArguments } from "@/lib/work";
import { t as tt, tr } from "@/lib/i18n";
import { GrantChoices } from "@/features/permissions/GrantChoices";

export function ReviewsPage() {
  const approvals = useApprovalsPending();
  const reviews = useReviewsPending();
  const decided = useApprovalsDecided();
  const cards = useRef<HTMLElement>(null);

  // J and K step through the approval cards; the card itself handles A and D.
  const step = (from: HTMLElement, delta: number) => {
    const all = [...(cards.current?.querySelectorAll<HTMLElement>("[data-approval]") ?? [])];
    all[all.indexOf(from) + delta]?.focus();
  };

  return (
    <Page title={tt("reviews.title")} description={tt("reviews.description")}>
      <section ref={cards} aria-label={tt("reviews.approvals")} className="stack">
        <header className="section-head">
          <h2 id="approvals-heading">{tt("reviews.approvals")}</h2>
          {approvals.data && approvals.data.length > 0 && (
            <span className="faint key-legend">
              <Kbd>J</Kbd>
              <Kbd>K</Kbd> {tt("reviews.keyMove")} · <Kbd>Alt+A</Kbd> {tt("reviews.keyAllow")} · <Kbd>D</Kbd> {tt("reviews.keyDeny")}
            </span>
          )}
        </header>
        {approvals.error && <ErrorState error={approvals.error} title={tt("reviews.approvalsFailed")} onRetry={() => void approvals.refetch()} />}
        {approvals.isPending && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {approvals.data && approvals.data.length === 0 && (
          <div className="panel">
            <EmptyState compact icon={ShieldCheck} title={tt("reviews.noApprovals")}>
              <p>{tt("reviews.noApprovalsBody")}</p>
            </EmptyState>
          </div>
        )}
        {(approvals.data ?? []).map((a) => (
          <ApprovalCard key={a.request.id} view={a} onStep={step} />
        ))}
      </section>

      <section aria-label={tt("reviews.workToReview")} className="stack">
        <header className="section-head">
          <h2>{tt("reviews.workToReview")}</h2>
        </header>
        {reviews.error && <ErrorState error={reviews.error} title={tt("reviews.reviewsFailed")} onRetry={() => void reviews.refetch()} />}
        {reviews.isPending && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {reviews.data && reviews.data.length === 0 && (
          <div className="panel">
            <EmptyState compact icon={ClipboardCheck} title={tt("reviews.noReviews")}>
              <p>{tt("reviews.noReviewsBody")}</p>
            </EmptyState>
          </div>
        )}
        {(reviews.data ?? []).map((t) => (
          <ReviewCard key={t.detail.task.id} view={t} />
        ))}
      </section>

      {(decided.data ?? []).length > 0 && (
        <Panel title={tt("reviews.recentlyDecided")} flush>
          <ul className="fact-list">
            {(decided.data ?? []).map((a) => (
              <li key={a.request.id}>
                <span className="truncate">
                  <span className="mono">{a.request.tool}</span> <span className="muted selectable">{a.request.summary}</span>
                </span>
                <span className="row-actions">
                  <span className="faint">
                    {a.employee_name ?? tt("reviews.unknownEmployee")} · {a.request.decided_at ? formatRelative(a.request.decided_at) : ""}
                  </span>
                  <Badge tone={a.request.status === "rejected" ? "danger" : "ok"}>{a.request.status === "executed" ? tt("reviews.allowedAndRun") : tr(`reviews.reqStatus.${a.request.status}`, humanize(a.request.status))}</Badge>
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </Page>
  );
}

function reportOutcome(outcome: ApprovalOutcome, approved: boolean) {
  const continued = outcome.resumed ? tt("reviews.continuing") : tt("reviews.notContinued", { reason: outcome.not_resumed_reason ?? tt("reviews.noReason") });
  if (!approved) {
    toast("info", tt("reviews.deniedToast"), continued);
    return;
  }
  const result = outcome.result;
  if (result && result.status !== "success") toast("error", tt("reviews.allowedFailed", { tool: outcome.request.tool }), `${result.error?.message ?? result.content} ${continued}`);
  else toast("success", tt("reviews.allowedRan", { tool: outcome.request.tool }), continued);
}

/**
 * Where focus goes once a decision removes this card: the next card, else the previous one,
 * else the Approvals heading. Chosen before the card disappears.
 */
function focusAfterDecision(card: HTMLElement | null): () => void {
  const all = [...document.querySelectorAll<HTMLElement>("[data-approval]")];
  const i = card ? all.indexOf(card) : -1;
  const next = i >= 0 ? (all[i + 1] ?? all[i - 1] ?? null) : null;
  return () => {
    if (card?.isConnected && card.contains(document.activeElement)) return;
    if (next?.isConnected) next.focus();
    else {
      const heading = document.getElementById("approvals-heading");
      if (heading) focusProgrammatically(heading);
    }
  };
}

function ApprovalCard({ view, onStep }: { view: ApprovalView; onStep: (from: HTMLElement, delta: number) => void }) {
  const client = useQueryClient();
  const r = view.request;
  const cardRef = useRef<HTMLElement>(null);
  const [denying, setDenying] = useState(false);
  const [reason, setReason] = useState("");
  const decide = useMutation({
    mutationFn: (approve: boolean) => (approve ? api.approvalApprove(r.id, null) : api.approvalReject(r.id, reason.trim() || null)),
    onSuccess: async (outcome, approve) => {
      const refocus = focusAfterDecision(cardRef.current);
      reportOutcome(outcome, approve);
      await Promise.all([queryKeys.approvals, queryKeys.work, queryKeys.tasks].map((key) => client.invalidateQueries({ queryKey: key })));
      refocus();
    },
  });

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    // Only when the card itself has focus: typing a reason must not trigger a decision.
    if (e.target !== e.currentTarget || e.ctrlKey || e.metaKey || decide.isPending) return;
    const key = e.key.toLowerCase();
    // Allowing runs a real action, so it needs Alt: a stray key or a dictated word must not approve.
    if (e.altKey) {
      if (key !== "a") return;
      decide.mutate(true);
    } else if (key === "j") onStep(e.currentTarget, 1);
    else if (key === "k") onStep(e.currentTarget, -1);
    else if (key === "d") setDenying(true);
    else return;
    e.preventDefault();
  };

  return (
    <article ref={cardRef} className="approval-card" data-approval tabIndex={0} aria-keyshortcuts="Alt+A D J K" onKeyDown={onKeyDown} aria-label={tt("reviews.requestFrom", { name: view.employee_name ?? tt("reviews.anEmployee"), summary: r.summary })}>
      <header className="approval-who">
        <Avatar name={view.employee_name ?? "?"} />
        <div className="approval-who-text">
          <strong>
            {view.employee_name ? (
              <Link to={`/employees/${r.employee_id}`} className="strong-link">
                {view.employee_name}
              </Link>
            ) : (
              tt("reviews.unknownEmployee")
            )}{" "}
            <span className="muted">{tt("reviews.wantsToUse")}</span> <span className="mono">{r.tool}</span>
          </strong>
          <small className="muted">
            {[view.employee_title, view.company_name].filter(Boolean).join(" · ")}
            {r.task_id && (
              <>
                {` · ${tt("reviews.for")} `}
                <Link to={`/tasks/${r.task_id}`} className="link-btn">
                  {view.task_title ?? tt("reviews.aTask")}
                </Link>
              </>
            )}
            {` · ${tt("reviews.asked", { when: formatRelative(r.created_at) })}`}
          </small>
        </div>
        <RiskMark risk={r.risk} />
      </header>

      <p className="approval-summary selectable">{r.summary}</p>
      <div className="approval-action">
        <div className="approval-action-head">
          <span>{tt("reviews.exactlyWhat")}</span>
          <span className="faint">{r.effect === "read" ? tt("reviews.effectRead") : r.effect === "write" ? tt("reviews.effectWrite") : tt("reviews.effectNetwork")}</span>
        </div>
        <pre className="code-plain selectable">{prettyArguments(r.arguments)}</pre>
        <div className="approval-cwd">
          <span className="faint">{tt("reviews.workingFolder")}</span> <span className="mono selectable">{r.workspace_root || tt("reviews.noneLower")}</span>
        </div>
      </div>
      <p className="muted approval-why">
        {tt(view.policy === "always_ask" ? "reviews.why.always_ask" : view.policy === "ask_for_high_risk" ? "reviews.why.ask_for_high_risk" : "reviews.why.authority")}{" "}
        {tt("reviews.allowingRunsOnce")}
      </p>

      {!denying && <GrantChoices approvalId={r.id} disabled={decide.isPending} />}
      {decide.error && <ErrorState compact error={decide.error} title={tt("reviews.decisionFailed")} />}
      {denying && (
        <label className="approval-reason">
          <span>{tt("reviews.reasonLabel")}</span>
          <input
            className="input"
            value={reason}
            autoFocus
            onChange={(e) => setReason(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") decide.mutate(false);
              if (e.key === "Escape") {
                e.stopPropagation();
                setDenying(false);
              }
            }}
          />
        </label>
      )}
      <footer className="approval-actions">
        {denying ? (
          <>
            <Button variant="ghost" onClick={() => setDenying(false)}>
              {tt("common.back")}
            </Button>
            <Button variant="danger" onClick={() => decide.mutate(false)} busy={decide.isPending}>
              {tt("reviews.deny")}
            </Button>
          </>
        ) : (
          <>
            <Button onClick={() => setDenying(true)} disabled={decide.isPending}>
              {tt("reviews.deny")}
            </Button>
            <Button variant="primary" onClick={() => decide.mutate(true)} busy={decide.isPending}>
              {tt("reviews.allowOnce")}
            </Button>
          </>
        )}
      </footer>
    </article>
  );
}

function ReviewCard({ view }: { view: TaskView }) {
  const client = useQueryClient();
  const task = view.detail.task;
  const criteria = task.spec.acceptance_criteria;
  const unverified = new Map(view.detail.unverified_criteria.map((u) => [u.index, u]));
  const [checked, setChecked] = useState<ReadonlySet<number>>(new Set());
  const [sendingBack, setSendingBack] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [restart, setRestart] = useState(true);
  const refresh = () => {
    for (const key of [queryKeys.reviews, queryKeys.tasks, queryKeys.work]) void client.invalidateQueries({ queryKey: key });
  };
  const complete = useMutation({
    mutationFn: () => api.reviewComplete(task.id, [...checked].map((index) => ({ index }))),
    onSuccess: (done) => {
      toast("success", tt("reviews.taskCompleted"), done.title);
      refresh();
    },
  });
  const sendBack = useMutation({
    mutationFn: () => api.reviewSendBack(task.id, feedback, restart),
    onSuccess: (sent) => {
      toast("info", tt("reviews.sentBack"), restart ? tt("reviews.workingAgain", { name: view.assignee?.name ?? tt("reviews.theEmployee"), title: sent.title }) : sent.title);
      refresh();
    },
  });
  const outstanding = [...unverified.keys()].filter((i) => !checked.has(i)).length;
  const result = task.result;

  return (
    <article className="review-card">
      <header className="approval-who">
        <Avatar name={view.assignee?.name ?? "?"} />
        <div className="approval-who-text">
          <strong>
            <Link to={`/tasks/${task.id}`} className="strong-link">
              {task.title}
            </Link>
          </strong>
          <small className="muted">
            {tt("reviews.handedInBy", { name: view.assignee?.name ?? tt("reviews.anUnknownEmployee") })} · {view.company_name} · {formatRelative(task.updated_at)}
          </small>
        </div>
      </header>

      {result?.summary ? <p className="prose selectable">{result.summary}</p> : <p className="muted">{tt("reviews.noSummary")}</p>}
      {view.runs[0] && (
        <p>
          <Link to={`/agents/${view.runs[0].id}`} className="link-btn">
            {tt("reviews.readFullRun")}
          </Link>
        </p>
      )}

      {criteria.length === 0 ? (
        <p className="muted">{tt("reviews.noCriteria")}</p>
      ) : (
        <ul className="review-criteria">
          {criteria.map((c, i) => {
            const problem = unverified.get(i);
            const evidence = (result?.evidence ?? []).filter((e) => e.criterion_index === i);
            return (
              <li key={i}>
                <label>
                  <input
                    type="checkbox"
                    checked={!problem || checked.has(i)}
                    disabled={!problem}
                    onChange={(e) =>
                      setChecked((s) => {
                        const next = new Set(s);
                        if (e.target.checked) next.add(i);
                        else next.delete(i);
                        return next;
                      })
                    }
                  />
                  <span className="selectable">{c}</span>
                </label>
                <small className="criteria-state">
                  {!problem ? tt("reviews.hasEvidence") : problem.problem === "failing_evidence" ? tt("reviews.failingEvidence") : tt("reviews.noEvidence")}
                </small>
                {evidence.map((e, j) => (
                  <small key={j} className="criteria-evidence selectable">
                    {tr(`reviews.evidenceKind.${e.kind}`, humanize(e.kind))} · {e.passed ? tt("reviews.passed") : tt("reviews.failed")} · {e.verified_by ? tt("reviews.fromEmployee") : tt("reviews.fromYou")} · {e.description}
                  </small>
                ))}
              </li>
            );
          })}
        </ul>
      )}

      {complete.error && <ErrorState compact error={complete.error} title={tt("reviews.completeFailed")} />}
      {sendBack.error && <ErrorState compact error={sendBack.error} title={tt("reviews.sendBackFailed")} />}
      {sendingBack && (
        <div className="review-sendback">
          <label className="approval-reason">
            <span>{tt("reviews.whatNeedsToChange")}</span>
            <textarea className="textarea" rows={3} value={feedback} autoFocus onChange={(e) => setFeedback(e.target.value)} />
          </label>
          <Switch checked={restart} onChange={setRestart} label={tt("reviews.startAgain")} />
        </div>
      )}
      <footer className="approval-actions">
        {sendingBack ? (
          <>
            <Button variant="ghost" onClick={() => setSendingBack(false)}>
              {tt("common.back")}
            </Button>
            <Button variant="primary" onClick={() => sendBack.mutate()} busy={sendBack.isPending} disabled={!feedback.trim()}>
              {tt("reviews.sendBack")}
            </Button>
          </>
        ) : (
          <>
            {outstanding > 0 && <span className="muted">{tt("reviews.stillToCheck", { count: outstanding })}</span>}
            <Button onClick={() => setSendingBack(true)} disabled={complete.isPending}>
              {tt("reviews.sendBack")}
            </Button>
            <Button variant="primary" onClick={() => complete.mutate()} busy={complete.isPending} disabled={outstanding > 0}>
              {criteria.length > 0 ? tt("reviews.markVerified") : tt("reviews.acceptComplete")}
            </Button>
          </>
        )}
      </footer>
    </article>
  );
}
