import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ClipboardCheck, ShieldCheck } from "lucide-react";
import { useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import { Avatar, RiskMark } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Kbd, Page, Panel, Skeleton, Switch } from "@/components/ui";
import { api, type ApprovalOutcome, type ApprovalView, type TaskView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative, humanize, plural } from "@/lib/format";
import { useApprovalsDecided, useApprovalsPending, useReviewsPending } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { prettyArguments } from "@/lib/work";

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
    <Page title="Reviews" description="What is waiting for your decision: actions an employee may not take alone, and finished work to check.">
      <section ref={cards} aria-label="Approvals" className="stack">
        <header className="section-head">
          <h2>Approvals</h2>
          {approvals.data && approvals.data.length > 0 && (
            <span className="faint key-legend">
              <Kbd>J</Kbd>
              <Kbd>K</Kbd> move · <Kbd>A</Kbd> allow once · <Kbd>D</Kbd> deny
            </span>
          )}
        </header>
        {approvals.error && <ErrorState error={approvals.error} title="Approvals could not be loaded" onRetry={() => void approvals.refetch()} />}
        {approvals.isPending && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {approvals.data && approvals.data.length === 0 && (
          <div className="panel">
            <EmptyState compact icon={ShieldCheck} title="Nothing is waiting for approval">
              <p>When an employee wants to do something its company's policy does not let it do alone, the exact action appears here and nothing runs until you decide.</p>
            </EmptyState>
          </div>
        )}
        {(approvals.data ?? []).map((a) => (
          <ApprovalCard key={a.request.id} view={a} onStep={step} />
        ))}
      </section>

      <section aria-label="Work to review" className="stack">
        <header className="section-head">
          <h2>Work to review</h2>
        </header>
        {reviews.error && <ErrorState error={reviews.error} title="Reviews could not be loaded" onRetry={() => void reviews.refetch()} />}
        {reviews.isPending && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {reviews.data && reviews.data.length === 0 && (
          <div className="panel">
            <EmptyState compact icon={ClipboardCheck} title="No work is waiting for review">
              <p>When an employee hands in a task that has acceptance criteria, it stops here until you have checked each one.</p>
            </EmptyState>
          </div>
        )}
        {(reviews.data ?? []).map((t) => (
          <ReviewCard key={t.detail.task.id} view={t} />
        ))}
      </section>

      {(decided.data ?? []).length > 0 && (
        <Panel title="Recently decided" flush>
          <ul className="fact-list">
            {(decided.data ?? []).map((a) => (
              <li key={a.request.id}>
                <span className="truncate">
                  <span className="mono">{a.request.tool}</span> <span className="muted selectable">{a.request.summary}</span>
                </span>
                <span className="row-actions">
                  <span className="faint">
                    {a.employee_name ?? "Unknown employee"} · {a.request.decided_at ? formatRelative(a.request.decided_at) : ""}
                  </span>
                  <Badge tone={a.request.status === "rejected" ? "danger" : "ok"}>{a.request.status === "executed" ? "Allowed and run" : humanize(a.request.status)}</Badge>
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
  const continued = outcome.resumed ? "The employee is continuing with the result." : `The run was not continued: ${outcome.not_resumed_reason ?? "no reason given"}.`;
  if (!approved) {
    toast("info", "Denied. The action did not run.", continued);
    return;
  }
  const result = outcome.result;
  if (result && result.status !== "success") toast("error", `Allowed, but ${outcome.request.tool} did not succeed`, `${result.error?.message ?? result.content} ${continued}`);
  else toast("success", `Allowed. ${outcome.request.tool} ran once.`, continued);
}

function ApprovalCard({ view, onStep }: { view: ApprovalView; onStep: (from: HTMLElement, delta: number) => void }) {
  const client = useQueryClient();
  const r = view.request;
  const [denying, setDenying] = useState(false);
  const [reason, setReason] = useState("");
  const decide = useMutation({
    mutationFn: (approve: boolean) => (approve ? api.approvalApprove(r.id, null) : api.approvalReject(r.id, reason.trim() || null)),
    onSuccess: (outcome, approve) => {
      reportOutcome(outcome, approve);
      for (const key of [queryKeys.approvals, queryKeys.work, queryKeys.tasks]) void client.invalidateQueries({ queryKey: key });
    },
  });

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    // Only when the card itself has focus: typing a reason must not trigger a decision.
    if (e.target !== e.currentTarget || e.ctrlKey || e.metaKey || e.altKey || decide.isPending) return;
    const key = e.key.toLowerCase();
    if (key === "j") onStep(e.currentTarget, 1);
    else if (key === "k") onStep(e.currentTarget, -1);
    else if (key === "a") decide.mutate(true);
    else if (key === "d") setDenying(true);
    else return;
    e.preventDefault();
  };

  return (
    <article className="approval-card" data-approval tabIndex={0} onKeyDown={onKeyDown} aria-label={`Approval request from ${view.employee_name ?? "an employee"}: ${r.summary}`}>
      <header className="approval-who">
        <Avatar name={view.employee_name ?? "?"} />
        <div className="approval-who-text">
          <strong>
            {view.employee_name ? (
              <Link to={`/employees/${r.employee_id}`} className="strong-link">
                {view.employee_name}
              </Link>
            ) : (
              "Unknown employee"
            )}{" "}
            <span className="muted">wants to use</span> <span className="mono">{r.tool}</span>
          </strong>
          <small className="muted">
            {[view.employee_title, view.company_name].filter(Boolean).join(" · ")}
            {r.task_id && (
              <>
                {" · for "}
                <Link to={`/tasks/${r.task_id}`} className="link-btn">
                  {view.task_title ?? "a task"}
                </Link>
              </>
            )}
            {" · asked "}
            {formatRelative(r.created_at)}
          </small>
        </div>
        <RiskMark risk={r.risk} />
      </header>

      <p className="approval-summary selectable">{r.summary}</p>
      <div className="approval-action">
        <div className="approval-action-head">
          <span>Exactly what will run</span>
          <span className="faint">{r.effect === "read" ? "Reads only" : r.effect === "write" ? "Changes files or data" : "Reaches outside this machine"}</span>
        </div>
        <pre className="code-plain selectable">{prettyArguments(r.arguments)}</pre>
        <div className="approval-cwd">
          <span className="faint">Working folder</span> <span className="mono selectable">{r.workspace_root || "none"}</span>
        </div>
      </div>
      <p className="muted approval-why">
        Asked because{" "}
        {view.policy === "always_ask"
          ? "this company's policy asks you before every action that changes something."
          : view.policy === "ask_for_high_risk"
            ? "this company's policy asks you before high-risk actions."
            : "the action is above what this employee may decide alone."}{" "}
        Allowing runs it once with exactly these arguments; a later request asks again.
      </p>

      {decide.error && <ErrorState compact error={decide.error} title="The decision could not be recorded" />}
      {denying && (
        <label className="approval-reason">
          <span>Reason (optional, the employee is told)</span>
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
              Back
            </Button>
            <Button variant="danger" onClick={() => decide.mutate(false)} busy={decide.isPending}>
              Deny
            </Button>
          </>
        ) : (
          <>
            <Button onClick={() => setDenying(true)} disabled={decide.isPending}>
              Deny
            </Button>
            <Button variant="primary" onClick={() => decide.mutate(true)} busy={decide.isPending}>
              Allow once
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
      toast("success", "Task completed", done.title);
      refresh();
    },
  });
  const sendBack = useMutation({
    mutationFn: () => api.reviewSendBack(task.id, feedback, restart),
    onSuccess: (sent) => {
      toast("info", "Sent back", restart ? `${view.assignee?.name ?? "The employee"} is working on "${sent.title}" again.` : sent.title);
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
            Handed in by {view.assignee?.name ?? "an unknown employee"} · {view.company_name} · {formatRelative(task.updated_at)}
          </small>
        </div>
      </header>

      {result?.summary ? <p className="prose selectable">{result.summary}</p> : <p className="muted">The employee handed this in without a summary.</p>}
      {view.runs[0] && (
        <p>
          <Link to={`/agents/${view.runs[0].id}`} className="link-btn">
            Read the full run
          </Link>
        </p>
      )}

      {criteria.length === 0 ? (
        <p className="muted">This task has no acceptance criteria, so there is nothing to tick: completing it accepts the work as it is.</p>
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
                  {!problem ? "Already has passing evidence" : problem.problem === "failing_evidence" ? "The evidence recorded says this is not met. Tick it only if you have checked it yourself." : "No evidence recorded. Tick it once you have checked it yourself."}
                </small>
                {evidence.map((e, j) => (
                  <small key={j} className="criteria-evidence selectable">
                    {humanize(e.kind)} · {e.passed ? "passed" : "failed"} · {e.verified_by ? "from an employee" : "from you"} · {e.description}
                  </small>
                ))}
              </li>
            );
          })}
        </ul>
      )}

      {complete.error && <ErrorState compact error={complete.error} title="The task could not be completed" />}
      {sendBack.error && <ErrorState compact error={sendBack.error} title="The work could not be sent back" />}
      {sendingBack && (
        <div className="review-sendback">
          <label className="approval-reason">
            <span>What needs to change</span>
            <textarea className="textarea" rows={3} value={feedback} autoFocus onChange={(e) => setFeedback(e.target.value)} />
          </label>
          <Switch checked={restart} onChange={setRestart} label="Start work again straight away" />
        </div>
      )}
      <footer className="approval-actions">
        {sendingBack ? (
          <>
            <Button variant="ghost" onClick={() => setSendingBack(false)}>
              Back
            </Button>
            <Button variant="primary" onClick={() => sendBack.mutate()} busy={sendBack.isPending} disabled={!feedback.trim()}>
              Send back
            </Button>
          </>
        ) : (
          <>
            {outstanding > 0 && <span className="muted">{plural(outstanding, "criterion", "criteria")} still to check</span>}
            <Button onClick={() => setSendingBack(true)} disabled={complete.isPending}>
              Send back
            </Button>
            <Button variant="primary" onClick={() => complete.mutate()} busy={complete.isPending} disabled={outstanding > 0}>
              {criteria.length > 0 ? "Mark verified and complete" : "Accept and complete"}
            </Button>
          </>
        )}
      </footer>
    </article>
  );
}
