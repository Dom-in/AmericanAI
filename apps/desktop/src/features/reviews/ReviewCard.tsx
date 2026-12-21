import { ResultText } from "@/components/ResultText";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { Avatar } from "@/components/work";
import { Button, ErrorState, Switch } from "@/components/ui";
import { api, type TaskView } from "@/lib/api";
import { reviewInboxApi } from "@/lib/api-review-inbox";
import { queryKeys } from "@/lib/events";
import { formatRelative, humanize } from "@/lib/format";
import { toast } from "@/lib/toast";
import { t as tt, tr } from "@/lib/i18n";
import { OwnerNoteComments } from "@/features/passage-comments/OwnerNoteComments";
import { acceptedMessage } from "@/features/merged-done/MergedDone";
import { TaskTests } from "@/features/testing/TaskTests";
import { cleanComments, composeFeedback, type ReviewComment } from "./inbox-logic";
import { taskTitle } from "@/lib/backendText";

/**
 * Handed-in work. In the inbox, `fingerprint` is what the owner is looking at: completing goes
 * through `review_inbox_complete`, which refuses when the work changed since, then takes the
 * same review path (authorised and audited). `comments` are the owner's batched comments,
 * sent back with the feedback as one follow-up.
 */
export function ReviewCard({ view, fingerprint, comments = [], onSentBack }: { view: TaskView; fingerprint?: string; comments?: readonly ReviewComment[]; onSentBack?: () => void }) {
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
    mutationFn: () => {
      const verified = [...checked].map((index) => ({ index }));
      return fingerprint ? reviewInboxApi.complete(task.id, fingerprint, verified) : api.reviewComplete(task.id, verified);
    },
    onSuccess: (done) => {
      toast("success", acceptedMessage(done, tt("reviews.taskCompleted")), done.title);
      refresh();
    },
    // A refusal because the work changed reloads the inbox, so the new version is shown.
    onError: refresh,
  });
  const sendBack = useMutation({
    mutationFn: () => api.reviewSendBack(task.id, composeFeedback(feedback, comments), restart),
    onSuccess: (sent) => {
      toast("info", tt("reviews.sentBack"), restart ? tt("reviews.workingAgain", { name: view.assignee?.name ?? tt("reviews.theEmployee"), title: sent.title }) : sent.title);
      onSentBack?.();
      refresh();
    },
  });
  const outstanding = [...unverified.keys()].filter((i) => !checked.has(i)).length;
  const pendingComments = cleanComments(comments).length;
  const canSendBack = feedback.trim().length > 0 || pendingComments > 0;
  const result = task.result;

  return (
    <article className="review-card">
      <header className="approval-who">
        <Avatar id={view.assignee?.id} name={view.assignee?.name ?? "?"} />
        <div className="approval-who-text">
          <strong>
            <Link to={`/tasks/${task.id}`} className="strong-link">
              {taskTitle(task.title)}
            </Link>
          </strong>
          <small className="muted">
            {tt("reviews.handedInBy", { name: view.assignee?.name ?? tt("reviews.anUnknownEmployee") })} · {view.company_name} · {formatRelative(task.updated_at)}
          </small>
        </div>
      </header>

      {!result?.summary ? (
        <p className="muted">{tt("reviews.noSummary")}</p>
      ) : view.assignee ? (
        <ResultText
          text={result.summary}
          around={(words, lines) => (
            <OwnerNoteComments id={`result:${task.id}`} title={task.title} passages={lines} runId={null} taskId={task.id}>
              {words}
            </OwnerNoteComments>
          )}
        />
      ) : (
        <ResultText text={result.summary} />
      )}
      {view.runs[0] && (
        <p>
          <Link to={`/agents/${view.runs[0].id}`} className="link-btn">
            {tt("reviews.readFullRun")}
          </Link>
        </p>
      )}

      <TaskTests companyId={task.company} taskId={task.id} />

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
          {pendingComments > 0 && <p className="muted">{tt("reviewInbox.commentsGoWith", { count: pendingComments })}</p>}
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
            <Button variant="primary" onClick={() => sendBack.mutate()} busy={sendBack.isPending} why={!canSendBack && tt("whyOff.write")}>
              {tt("reviews.sendBack")}
            </Button>
          </>
        ) : (
          <>
            {outstanding > 0 && <span className="muted">{tt("reviews.stillToCheck", { count: outstanding })}</span>}
            <Button onClick={() => setSendingBack(true)} disabled={complete.isPending}>
              {tt("reviews.sendBack")}
            </Button>
            <Button variant="primary" onClick={() => complete.mutate()} busy={complete.isPending} why={outstanding > 0 && tt("reviews.stillToCheck", { count: outstanding })}>
              {criteria.length > 0 ? tt("reviews.markVerified") : tt("reviews.acceptComplete")}
            </Button>
          </>
        )}
      </footer>
    </article>
  );
}
