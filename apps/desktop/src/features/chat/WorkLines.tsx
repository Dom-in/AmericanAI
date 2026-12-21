/** An employee's work between the messages: one quiet line each, opening into the details. */
import { Check, ChevronRight, CircleAlert, Circle, CircleCheck, LoaderCircle, Pause } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { Skeleton, cx } from "@/components/ui";
import type { RunDetail, RunSummary, ToolExecution } from "@/lib/api";
import type { ChatActivity } from "@/lib/api-chat";
import { PLAN_SUBMIT } from "@/lib/api-plan-first";
import { formatClock } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { useReviewInbox, useRun, useTask } from "@/lib/queries";
import { TASK_STATUS, formatDuration } from "@/lib/work";
import { WorkLine } from "@/features/agents/lines";
import { ContextMeter } from "@/features/context-meter/ContextMeter";
import { SaveAsSkillButton } from "@/features/agents/SaveAsSkillButton";
import { QuestionCards, useOpenQuestions } from "@/features/questions/QuestionCards";
import { ApprovalCard } from "@/features/reviews/ApprovalCard";
import type { Person } from "./people";
import { PersonAvatar, WorkingDots } from "./PersonAvatar";
import { callText, currentCall, endedAt, helpersOf, planOf } from "./work";
import { BackendReason } from "@/components/BackendReason";
import { backendLine, taskTitle } from "@/lib/backendText";

/** Builds what a line opens to at the first opening, so closed lines load nothing. */
function WhenOpened({ children }: { children: () => ReactNode }) {
  const mark = useRef<HTMLDivElement>(null);
  const [opened, setOpened] = useState(false);
  useEffect(() => {
    const line = mark.current?.closest("details");
    if (!line) return;
    const look = () => line.open && setOpened(true);
    look();
    line.addEventListener("toggle", look);
    return () => line.removeEventListener("toggle", look);
  }, []);
  return <div ref={mark}>{opened && children()}</div>;
}

function Calls({ executions, runId, live = false }: { executions: readonly ToolExecution[]; runId: string; live?: boolean }) {
  const t = useT();
  return (
    <>
      {executions.length === 0 ? (
        <p className="faint">{t("chat.noSteps")}</p>
      ) : (
        <ol className="calls">
          {executions.map((e) => (
            <li key={e.call_id}>
              <WorkLine
                icon={e.status === "started" ? LoaderCircle : e.status === "succeeded" ? Check : CircleAlert}
                iconClass={e.status === "started" ? "spin" : e.status === "succeeded" ? "faint" : "tone-warn"}
                meta={e.status === "failed" || e.status === "uncertain" ? t(`chat.callState.${e.status}`) : undefined}
              >
                {callText(e)}
              </WorkLine>
            </li>
          ))}
        </ol>
      )}
      {live && (
        <div className="fold-context">
          <ContextMeter target={{ run: runId }} bare />
        </div>
      )}
      <Link to={`/agents/${runId}`} className="link-btn fold-more">
        {t("chat.fullRecord")}
      </Link>
    </>
  );
}

/** A run that ended: what it was, how it ended, and its steps on request. */
export function FinishedRun({ run: r, answer }: { run: RunSummary; /** It was started by a message in this chat. */ answer: boolean }) {
  const t = useT();
  const ok = r.status === "completed";
  const took = (Date.parse(endedAt(r)) - Date.parse(r.created_at)) / 1000;
  return (
    <WorkLine
      icon={ok ? CircleCheck : CircleAlert}
      iconClass={ok ? "tone-ok" : "tone-danger"}
      meta={
        <span className="num">
          {formatClock(endedAt(r))} · {formatDuration(took)}
        </span>
      }
      body={<WhenOpened>{() => (
            <>
              <RunCalls runId={r.id} />
              {ok && r.task_id && (
                <div className="fold-actions">
                  <SaveAsSkillButton runId={r.id} />
                </div>
              )}
            </>
          )}</WhenOpened>}
    >
      {t(ok ? "chat.runDone" : "chat.runFailed", { title: answer ? t("chat.answerWork") : (taskTitle(r.task_title) ?? t("chat.someWork")) })}
      {!ok && r.status_reason && <span className="muted">: <BackendReason text={r.status_reason} /></span>}
    </WorkLine>
  );
}

function RunCalls({ runId }: { runId: string }) {
  const t = useT();
  const run = useRun(runId);
  if (run.error) return <LoadProblem compact error={run.error} title={t("chat.stepsFailed")} onRetry={() => void run.refetch()} />;
  if (!run.data) return <Skeleton lines={2} />;
  return <Calls executions={run.data.executions} runId={runId} />;
}

/** What the employee is doing now: steps so far, the plan, held actions, and the current state in words. */
export function LiveWork({ person: p, detail, explained = false }: { person: Person; detail: RunDetail | undefined; /** Another line already says why they are on hold. */ explained?: boolean }) {
  const t = useT();
  const { activity } = p;
  const questions = useOpenQuestions();
  if (activity.presence === "idle") return null;
  // The card asks in full, so no second line says that they wait.
  const asks = activity.presence === "waiting_for_you" && (questions.data ?? []).some((q) => q.employee_id === p.employee_id);
  const executions = detail?.executions ?? [];
  const plan = detail ? planOf(detail.notes) : null;
  return (
    <section className="live-work" aria-label={t("chat.workNow", { name: p.name })}>
      {detail && executions.length > 0 && (
        <WorkLine body={<WhenOpened>{() => <Calls executions={executions} runId={detail.run.id} live />}</WhenOpened>}>{t("chat.steps", { count: executions.length })}</WorkLine>
      )}
      {detail && plan && (
        <details className={cx("plan-card", activity.presence === "on_hold" && "is-on-hold")}>
          <summary>
            {activity.presence === "on_hold" ? <Pause size={18} aria-hidden className="faint" /> : <PlanRing done={plan.done} total={plan.steps.length} />}
            <span className="plan-title truncate">{taskTitle(detail.run.task_title) ?? t("chat.plan")}</span>
            <span className="num plan-count">
              <span aria-hidden>{`${plan.done}/${plan.steps.length}`}</span>
              <span className="sr-only">{t("chat.planCount", { done: plan.done, total: plan.steps.length })}</span>
            </span>
            <ChevronRight size={14} aria-hidden className="fold-chevron" />
          </summary>
          <ol className="plan-steps">
            {plan.steps.map((s, i) => (
              <li key={i} className={cx(s.done && "is-done")}>
                {s.done ? <CircleCheck size={15} aria-hidden /> : <Circle size={15} aria-hidden />}
                <span className="selectable">{s.text}</span>
                {s.done && <span className="sr-only">{t("chat.stepDone")}</span>}
              </li>
            ))}
          </ol>
        </details>
      )}
      {activity.presence === "waiting_for_you" && <HeldActions person={p} />}
      {activity.presence === "waiting_for_you" && <QuestionCards employeeId={p.employee_id} />}
      {!asks && !(explained && activity.presence === "on_hold") && <NowLine id={p.employee_id} name={p.name} activity={activity} call={currentCall(executions)} asked={detail?.run.status === "waiting_for_approval"} />}
    </section>
  );
}

/** Recorded steps done out of all, drawn as a ring; the numbers stand beside it. */
function PlanRing({ done, total }: { done: number; total: number }) {
  const c = 2 * Math.PI * 7;
  return (
    <svg className="plan-ring" width="18" height="18" viewBox="0 0 18 18" aria-hidden>
      <circle cx="9" cy="9" r="7" />
      <circle cx="9" cy="9" r="7" className="plan-ring-done" strokeDasharray={`${(c * done) / total} ${c}`} transform="rotate(-90 9 9)" />
    </svg>
  );
}

function NowLine({ id, name, activity, call, asked }: { id: string; name: string; activity: ChatActivity; call: ToolExecution | null; /** The card above already says what they wait for. */ asked: boolean }) {
  const t = useT();
  if (activity.presence === "working") {
    return (
      <p className="thread-working">
        <PersonAvatar id={id} name={name} speakName={call !== null} />
        <span className="truncate">{call ? callText(call) : t("chat.isWorking", { name })}</span>
        <WorkingDots />
      </p>
    );
  }
  const text = activity.presence === "waiting_for_you" ? t("chat.waitsForYou", { name }) : t("chat.isOnHold", { name });
  return (
    <p className="thread-working">
      <Pause size={15} aria-hidden className={activity.presence === "waiting_for_you" ? "tone-warn" : undefined} />
      <span>
        {text}
        {activity.reason && !asked && <span className="faint selectable"> {backendLine(activity.reason)}</span>}
      </span>
    </p>
  );
}

/**
 * Held actions, decided here with the same card and checks as the Reviews inbox: the item's
 * fingerprint goes with the decision, so an action that changed since it was shown is refused.
 */
function HeldActions({ person: p }: { person: Person }) {
  const t = useT();
  const inbox = useReviewInbox(p.companyId);
  const section = useRef<HTMLDivElement>(null);
  if (inbox.error) return <LoadProblem compact error={inbox.error} title={t("chat.heldFailed")} onRetry={() => void inbox.refetch()} />;
  const held = (inbox.data?.items ?? []).filter((i) => i.approval?.request.employee_id === p.employee_id);
  const step = (from: HTMLElement, delta: number) => {
    const all = [...(section.current?.querySelectorAll<HTMLElement>("[data-approval]") ?? [])];
    all[all.indexOf(from) + delta]?.focus();
  };
  return (
    <div className="held" ref={section}>
      {held.map((i) =>
        i.approval!.request.tool === PLAN_SUBMIT ? (
          <div key={i.key} className="ask-card">
            <p>{t("chat.planWaiting", { name: p.name })}</p>
            <Link to={i.approval!.request.task_id ? `/tasks/${i.approval!.request.task_id}` : "/reviews"} className="btn btn-primary btn-sm">
              {t("chat.readPlan")}
            </Link>
          </div>
        ) : (
          <ApprovalCard key={i.key} view={i.approval!} fingerprint={i.fingerprint} onStep={step} />
        ),
      )}
    </div>
  );
}

/** Colleagues this work was split between, while some of them are still at it. */
export function WaitingForReplies({ person: p, people }: { person: Person; people: readonly Person[] }) {
  const t = useT();
  const task = useTask(p.activity.presence === "idle" ? null : p.activity.task_id);
  const helpers = task.data ? helpersOf(task.data.detail.subtasks, p.employee_id) : [];
  const done = helpers.filter((h) => h.done).length;
  const [open, setOpen] = useState(true);
  const id = useId();
  if (helpers.length === 0 || done === helpers.length) return null;
  return (
    <nav className="waiting-card" aria-label={t("chat.waitingForReplies")}>
      <button type="button" className="waiting-head" aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => setOpen((o) => !o)}>
        <span>{t("chat.waitingForReplies")}</span>
        <span className="num waiting-count">
          <span aria-hidden>{`${done}/${helpers.length}`}</span>
          <span className="sr-only">{t("chat.repliesIn", { done, total: helpers.length })}</span>
        </span>
        <ChevronRight size={14} aria-hidden className="fold-chevron" />
      </button>
      {open && (
        <ul id={id}>
          {helpers.map((h) => {
            const who = people.find((x) => x.employee_id === h.employeeId);
            const state = h.done ? TASK_STATUS[h.status].label : who && who.activity.task_id === h.taskId ? t(`chat.presence.${who.activity.presence}`) : TASK_STATUS[h.status].label;
            return (
              <li key={h.taskId}>
                <Link to={who ? `/chat/${h.employeeId}` : `/tasks/${h.taskId}`}>
                  {who && <PersonAvatar id={who.employee_id} name={who.name} />}
                  <span className="waiting-name truncate">{who?.name ?? h.title}</span>
                  {who && <span className="waiting-task truncate">{h.title}</span>}
                  <span className={cx("waiting-state", h.done && "tone-ok")}>{state}</span>
                </Link>
              </li>
            );
          })}
        </ul>
      )}
    </nav>
  );
}
