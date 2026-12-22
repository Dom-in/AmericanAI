import { ResultText } from "@/components/ResultText";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Check, CircleHelp, Files, Pencil, Play, Square, X } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { Avatar, PriorityMark, RunRow, TaskStatusMark } from "@/components/work";
import { ApplySelect, Badge, Button, EmptyState, ErrorState, IconButton, Page, Panel, Skeleton, Spinner, Status } from "@/components/ui";
import { TASK_STATUSES, api, type TaskResult, type TaskStatus, type TaskSummary, type TaskView } from "@/lib/api";
import { runStatusApi } from "@/lib/api-run-status";
import { queryKeys } from "@/lib/events";
import { fromBackend, refusedBy } from "@/lib/refusals";
import { RefusalNotice } from "@/components/Refusal";
import { Spot } from "@/components/Spot";
import { formatClock, formatDateTime, formatRelative, humanize } from "@/lib/format";
import { useEmergencyStop, useOrgView, useTask, useTasks } from "@/lib/queries";
import { TASK_STATUS, formatDuration, isOpenTask } from "@/lib/work";
import { PausedAssignee } from "@/features/pauses/PausedAssignee";
import { usePausedEmployees } from "@/features/pauses/usePauses";
import { employeePause } from "@/lib/pauses";
import { LeftAssignee } from "./LeftAssignee";
import { TaskDialog } from "./TaskDialog";
import { TaskApprovals, focusHeldRequest } from "./TaskApprovals";
import { MoreOptions } from "./MoreOptions";
import { TaskNotes } from "./TaskNotes";
import { CostEstimateRows, SpendRows } from "./TaskCost";
import { WorkPlaceCard, useWorkPlace } from "@/features/work-place/WorkPlaceCard";
import { HandoverLine } from "@/features/limit-backup/HandoverLine";
import { RunStatus } from "@/features/run-status/RunStatus";
import { useOwnersTurn } from "@/features/run-status/ownersTurn";
import { LaunchQuestions } from "@/features/external-agents/LaunchQuestions";
import { questionsOf, useLaunchQuestions } from "@/features/external-agents/waitingLaunches";
import { AnalysisFiles } from "@/features/analysis-files/AnalysisFiles";
import { GoalReason } from "@/features/goals/GoalReason";
import { LearnedNote } from "@/features/learned/LearnedNote";
import { MergeStatusCard } from "@/features/merged-done/MergedDone";
import { OwnerNoteComments } from "@/features/passage-comments/OwnerNoteComments";
import { SpendCheckIns } from "@/features/spend-check-in/SpendCheckIns";
import { PullRequests } from "@/features/repositories/PullRequests";
import { repositoriesApi } from "@/lib/api-repositories";
import { pendingPlan } from "@/features/plan-first/logic";
import { PlanFirstSetting } from "@/features/plan-first/PlanFirstSetting";
import { TaskPlanPanel } from "@/features/plan-first/TaskPlanPanel";
import { TaskTests } from "@/features/testing/TaskTests";
import { t as tt, tr } from "@/lib/i18n";
import { BackendReason } from "@/components/BackendReason";
import { backendText, taskTitle, taskWaits } from "@/lib/backendText";
import { shownBody } from "@/features/chat/people";
import { HandOverPanel, useHandOver } from "@/features/bridge/HandOverPanel";
import { SaveAsButton } from "@/features/save-as/SaveAs";

export function TaskPage() {
  const { taskId } = useParams();
  const task = useTask(taskId ?? null);
  const v = task.data;
  return (
    <Page
      title={v ? taskTitle(v.detail.task.title) : tt("ui.task")}
      description={v ? `${v.company_name} · ${tt("tasks.createdWhen", { when: formatRelative(v.detail.task.created_at) })}` : undefined}
      actions={
        <>
          {v && <SaveAsButton target={{ kind: "task", taskId: v.detail.task.id }} name={taskTitle(v.detail.task.title)} />}
          {v && v.runs.length > 0 && (
            <Link to={`/files?task=${v.detail.task.id}`} className="btn btn-ghost">
              <Files size={14} aria-hidden />
              <span>{tt("fileLibrary.title")}</span>
            </Link>
          )}
          <Link to="/tasks" className="btn btn-ghost">
            <ArrowLeft size={14} aria-hidden />
            <span>{tt("tasks.allTasks")}</span>
          </Link>
        </>
      }
    >
      {task.error && <ErrorState error={task.error} title={tt("tasks.taskLoadFailed")} onRetry={() => void task.refetch()} />}
      {task.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {v && <TaskBody view={v} />}
    </Page>
  );
}

function TaskBody({ view }: { view: TaskView }) {
  const client = useQueryClient();
  const task = view.detail.task;
  const place = useWorkPlace(task.id, task.updated_at).data;
  const org = useOrgView(task.company, false);
  const handOver = useHandOver(task);
  const [editing, setEditing] = useState(false);
  const [failure, setFailure] = useState<{ what: string; error: Error } | null>(null);
  const open = isOpenTask(task.status);
  // Stopped by something only the owner can put right: the run's own line says what and has the button.
  const stopped = useOwnersTurn(view);
  // Its work can start: also again, when it failed.
  const failed = task.status === "failed";
  const startable = open || failed;
  const activeRun = view.runs.find((r) => r.executing) ?? null;
  const pendingApprovals = view.approvals.filter((a) => a.status === "pending");
  // The AI app its employee works through may not start before the owner says so.
  const launches = questionsOf(task, useLaunchQuestions().data);
  const navigate = useNavigate();
  // What still keeps it from starting: known before Start is pressed, and read again when the
  // owner comes back from putting one thing right, as there may be a second.
  const stop = useEmergencyStop();
  const startHold = useQuery({
    queryKey: [...queryKeys.tasks, "hold", task.id, stop.data?.engaged ?? false],
    queryFn: () => runStatusApi.taskHold(task.id),
    enabled: open && Boolean(task.assignee) && !view.executing && pendingApprovals.length === 0,
    staleTime: 0,
    refetchInterval: (q) => (q.state.data ? 10_000 : false),
  });
  const held = startHold.data ? fromBackend(startHold.data) : null;
  // The answer to a press already says it.
  const heldShown = held !== null && refusedBy(held)?.code !== refusedBy(failure?.error)?.code;
  // Handed in and waiting for the owner: checking it comes before more work on it.
  const toCheck = task.status === "reviewing" && !view.executing && pendingApprovals.length === 0;
  const ungiven = open && !task.assignee && !view.executing && pendingApprovals.length === 0;
  const people = (org.data?.employees ?? []).map((r) => r.employee).filter((e) => e.status !== "retired" || e.id === task.assignee);
  // Its employee is retired or suspended: the backend does not start it.
  const left = !view.executing && view.assignee && view.left_assignee ? { code: view.left_assignee, who: view.assignee } : null;
  // Its employee is paused: starting is refused until the owner lifts the pause.
  const paused = usePausedEmployees(startable && view.assignee ? task.company : null);
  const pause = startable && !view.executing && !left && view.assignee ? employeePause(paused.data, view.assignee.id) : null;

  const refresh = () => {
    void client.invalidateQueries({ queryKey: queryKeys.tasks });
    void client.invalidateQueries({ queryKey: queryKeys.work });
  };
  const act = useMutation({
    mutationFn: ({ run }: { what: string; run: () => Promise<unknown> }) => run(),
    onMutate: () => setFailure(null),
    onSuccess: refresh,
    // The reason the task rules or the work layer gave is shown as it is.
    onError: (error, { what }) => setFailure({ what, error }),
  });

  const giveAndStart = (employee: string) =>
    act.mutate({
      what: tt("tasks.startWork"),
      run: () => api.workAssignAndStart(task.id, employee),
    });
  const onlyAssign = (employee: string | null) => act.mutate({ what: tt("tasks.assignment"), run: () => api.taskAssign(task.id, employee) });
  const start = () =>
    act.mutate({
      what: tt("tasks.startWork"),
      run: () => (task.assignee && (failed || task.status === "backlog" || task.status === "planned") ? api.workAssignAndStart(task.id, task.assignee) : api.workStart(task.id)),
    });

  // Handed in: the result comes first, then what the owner has to do, then the details.
  const done = !view.executing && Boolean(task.result && (task.result.summary || task.result.failure));
  // "Waiting for your check" already stands in the status mark; a reason that only says it again is left out.
  const saysCheckAgain = toCheck && done && backendText(task.status_reason?.message).key === "wait.outsideWork";

  const facts = (
    <div className="panel-body">
      <GoalReason companyId={task.company} taskId={task.id} full />
      <dl className="dl">
        {!ungiven && (
          <>
            <dt>{tt("tasks.col.assignee.label")}</dt>
            <dd className="inline-control">
              {view.assignee && <Avatar id={view.assignee.id} name={view.assignee.name} size="sm" />}
              <ApplySelect
                className="select select-inline"
                label={tt("tasks.col.assignee.label")}
                applyLabel={tt("tasks.assign")}
                value={task.assignee ?? ""}
                disabled={!open || view.executing || handOver.away || act.isPending}
                onApply={(value) => onlyAssign(value || null)}
              >
                <option value="">{tt("tasks.nobody")}</option>
                {people.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.name} ({e.title})
                  </option>
                ))}
              </ApplySelect>
              {view.assignee && (
                <Link to={`/employees/${view.assignee.id}`} className="link-btn">
                  {tt("tasks.profile")}
                </Link>
              )}
            </dd>
          </>
        )}
        <dt>{tt("tasks.col.deadline.label")}</dt>
        <dd>{task.deadline ? formatDateTime(task.deadline) : <span className="muted">{tt("tasks.noDeadline")}</span>}</dd>
        {open && !view.executing && view.runs.length === 0 && <CostEstimateRows taskId={task.id} />}
        {(view.executing || view.runs.length > 0) && <SpendRows taskId={task.id} />}
        {view.detail.progress.percent != null && view.detail.progress.basis !== "status" && (
          <>
            <dt>{tt("tasks.progress")}</dt>
            <dd className="num">
              {view.detail.progress.basis === "criteria" ? tt("tasks.criteriaVerified", { done: view.detail.progress.done, total: view.detail.progress.total }) : tt("tasks.subtasksDone", { done: view.detail.progress.done, total: view.detail.progress.total })}
            </dd>
          </>
        )}
        {task.progress_note && (
          <>
            <dt>{tt("tasks.latestNote")}</dt>
            <dd className="selectable">
              {task.progress_note.text}{" "}
              <span className="faint">
                · {task.progress_note.self_reported ? tt("tasks.selfReported") : tt("tasks.recorded")} {formatRelative(task.progress_note.at)}
              </span>
            </dd>
          </>
        )}
      </dl>
    </div>
  );

  // Practice mode's line is shown in the owner's language, as in the chat.
  const summary = task.result?.summary ? shownBody(task.result.summary, false) : "";
  const result = task.result && (task.result.summary || task.result.failure) && (
      <Panel title={task.result.failure ? tt("tasks.resultFailed") : tt("tasks.result")}>
        {task.result.failure && <div className="tone-danger selectable"><BackendReason text={task.result.failure.message} /></div>}
        {summary &&
          (open && task.assignee ? (
            <ResultText
              text={summary}
              around={(words, lines) => (
                <OwnerNoteComments id={`result:${task.id}`} title={task.title} passages={lines} runId={null} taskId={task.id}>
                  {words}
                </OwnerNoteComments>
              )}
            />
          ) : (
            <ResultText text={summary} />
          ))}
        {task.result.deliverables.length > 0 && (
          <ul className="plain-list">
            {task.result.deliverables.map((d) => (
              <li key={d.location} className="selectable">
                <Deliverable item={d} />
              </li>
            ))}
          </ul>
        )}
      </Panel>
    );

  return (
    <>
      {failure && <ErrorState error={failure.error} title={tt("tasks.wasRefused", { what: failure.what })} />}
      {view.last_error && (
        <div className="board-refusal" role="alert">
          <X size={16} aria-hidden />
          <div className="board-refusal-body">
            <strong>{tt("tasks.lastAttemptFailed")}</strong>
            <p className="selectable">
              <BackendReason text={view.last_error.message} />
            </p>
            <p className="muted">
              {formatDateTime(view.last_error.at)} · <span className="mono">{view.last_error.code}</span>
            </p>
          </div>
          <Button size="sm" onClick={() => act.mutate({ what: tt("ui.dismiss"), run: () => api.workDismissError(task.id) })}>
            {tt("ui.dismiss")}
          </Button>
        </div>
      )}

      {heldShown && <RefusalNotice error={held} title={tt("refusals.taskHeld")} />}

      <SpendCheckIns companyId={task.company} taskId={task.id} />

      {done && result}

      <section className="panel">
        <div className="panel-body task-head">
          <div className="task-head-marks">
            {toCheck && done ? <Status tone="warn">{tt("runStatus.line.in_review")}</Status> : <TaskStatusMark status={task.status} />}
            {task.priority !== "normal" && <PriorityMark priority={task.priority} />}
            {task.category !== "other" && <Badge>{tr(`tasks.category.${task.category}`, humanize(task.category))}</Badge>}
            {view.executing && <Spinner label={activeRun ? tt("tasks.isWorkingOnIt", { name: activeRun.employee_name }) : tt("tasks.starting")} />}
            {/* While a request waits, its card below says it in plain words; why it failed stands in the result above. */}
            {task.status_reason && !saysCheckAgain && pendingApprovals.length === 0 && !place?.choose && !place?.trust && !held && !stopped && !(failed && done) && <span className="muted selectable"><BackendReason text={task.status_reason.message} waits={taskWaits(task.status)} /></span>}
          </div>
          <div className="task-head-actions">
            {toCheck && (
              <Link to="/reviews" className="btn btn-primary">
                <span>{tt("tasks.checkWork")}</span>
              </Link>
            )}
            {view.executing ? (
              <Button variant="danger-quiet" icon={Square} disabled={!activeRun || activeRun.stop_requested} busy={act.isPending} onClick={() => activeRun && act.mutate({ what: tt("app.stop"), run: () => api.workStop(activeRun.id) })}>
                {activeRun?.stop_requested ? tt("tasks.stoppingAfterStep") : tt("app.stop")}
              </Button>
            ) : pendingApprovals.length > 0 ? (
              // Held for a decision: continuing is done by deciding, not by a second button.
              <Button variant="primary" onClick={() => {
                  if (!focusHeldRequest()) void navigate("/reviews");
                }}>
                {tt("tasks.reviewRequest")}
              </Button>
            ) : (
              startable &&
              launches.length === 0 &&
              !stopped &&
              // The card under the task asks what is needed; starting again would stop there.
              !place?.choose &&
              !place?.trust &&
              task.assignee &&
              !handOver.away &&
              !left &&
              !pause && (
                <Button variant={toCheck ? "secondary" : "primary"} icon={Play} onClick={start} busy={act.isPending}>
                  {failed ? tt("common.retry") : view.runs.length > 0 ? tt("tasks.continueWork") : tt("tasks.startWork")}
                </Button>
              )
            )}
            <Button icon={Pencil} onClick={() => setEditing(true)} why={!open && tt("whyOff.taskOver")}>
              {tt("common.edit")}
            </Button>
          </div>
        </div>
        {stopped && (
          <div className="panel-body">
            <RunStatus runId={stopped} />
          </div>
        )}
        {ungiven && <GiveTask people={people} busy={act.isPending} onGive={giveAndStart} onAssign={onlyAssign} />}
        {left && (
          <LeftAssignee code={left.code} name={left.who.name} id={left.who.id} canGive={pendingApprovals.length === 0}>
            <GiveTask people={people.filter((e) => e.status !== "retired" && e.status !== "suspended")} busy={act.isPending} onGive={giveAndStart} onAssign={onlyAssign} />
          </LeftAssignee>
        )}
        {pause && view.assignee && (
          <PausedAssignee
            companyId={task.company}
            employee={view.assignee}
            hold={pause}
            names={{ company: view.company_name, departments: new Map((org.data?.departments ?? []).map((d) => [d.id, d.name] as const)) }}
          />
        )}
        {!done && facts}
      </section>

      <HandOverPanel task={task} last={handOver.last} computers={view.executing ? [] : handOver.computers} />

      <LaunchQuestions questions={launches} />
      <TaskApprovals task={task} pending={pendingApprovals} />

      <HandoverLine handover={place?.handover} />
      <WorkPlaceCard taskId={task.id} category={task.category} place={place} />
      <AnalysisFiles task={task} assignee={view.assignee} open={open} />

      <TaskPlanPanel taskId={task.id} pending={pendingPlan(view.approvals)} />

      {!done && result}

      <Spot id="task-pull-request">
        <PullRequests api={repositoriesApi} load={() => repositoriesApi.taskPullRequests(task.id)} loadKey={`${task.id}:${task.updated_at}`} onOpened={refresh} />
        <MergeStatusCard taskId={task.id} />
      </Spot>

      <LearnedNote taskId={task.id} />

      {done && (
        <section className="panel">{facts}</section>
      )}

      <div className="profile-grid">
        <Panel title={tt("tasks.fieldDescription")}>{task.description ? <p className="prose selectable">{task.description}</p> : <p className="muted">{tt("tasks.noDescription")}</p>}</Panel>
        <Spot id="task-conditions">
        <Panel title={tt("tasks.criteria")}>
          {task.spec.acceptance_criteria.length === 0 ? (
            <p className="muted">{tt("tasks.noCriteria")}</p>
          ) : (
            <ul className="criteria">
              {task.spec.acceptance_criteria.map((c, i) => {
                const problem = view.detail.unverified_criteria.find((u) => u.index === i);
                const evidence = (task.result?.evidence ?? []).filter((e) => e.criterion_index === i);
                return (
                  <li key={i}>
                    {problem ? (
                      problem.problem === "failing_evidence" ? (
                        <X size={14} aria-hidden className="tone-danger" />
                      ) : (
                        <CircleHelp size={14} aria-hidden className="faint" />
                      )
                    ) : (
                      <Check size={14} aria-hidden className="tone-ok" />
                    )}
                    <div>
                      <span className="selectable">{c}</span>
                      <small className="criteria-state">{problem ? (problem.problem === "failing_evidence" ? tt("tasks.evidenceNotMet") : tt("tasks.noEvidenceYet")) : tt("tasks.passingEvidence")}</small>
                      {evidence.map((e, j) => (
                        <small key={j} className="criteria-evidence selectable">
                          {humanize(e.kind)} · {e.passed ? tt("tasks.passed") : tt("tasks.failed")} · {e.description}
                        </small>
                      ))}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </Panel>
        </Spot>
      </div>

      <TaskTests companyId={task.company} taskId={task.id} />

      <TaskNotes taskId={task.id} open={open && task.assignee !== null} working={view.executing} />

      <MoreOptions label={tt("tasks.moreDetails")}>
        <section className="panel">
          <div className="panel-body">
            <dl className="dl">
              <dt>{tt("tasks.col.status.label")}</dt>
              <dd>
                <ApplySelect
                  className="select select-inline"
                  label={tt("tasks.changeStatus")}
                  applyLabel={tt("tasks.changeStatus")}
                  value={task.status}
                  disabled={view.executing || act.isPending}
                  onApply={(value) => {
                    const to = value as TaskStatus;
                    act.mutate({ what: tt("tasks.changingStatusTo", { status: TASK_STATUS[to].label }), run: () => api.taskTransition(task.id, { to }) });
                  }}
                >
                  {TASK_STATUSES.map((s) => (
                    <option key={s} value={s}>
                      {TASK_STATUS[s].label}
                    </option>
                  ))}
                </ApplySelect>
              </dd>
              <dt>{tt("tasks.timeInProgress")}</dt>
              <dd className="num">{view.detail.actual_seconds > 0 ? formatDuration(view.detail.actual_seconds) : <span className="muted">{tt("tasks.notStarted")}</span>}</dd>
            </dl>
          </div>
        </section>

        <Spot id="task-parts">
          <Dependencies view={view} disabled={!open} />
        </Spot>

        {open && (
          <Panel title={tt("planFirst.title")}>
            <PlanFirstSetting scope={{ scope: "task", id: task.id }} />
          </Panel>
        )}

        <Panel title={tt("tasks.runs")} flush>
          {view.runs.length === 0 ? (
            <EmptyState compact title={tt("tasks.nobodyWorked")}>
              <p>{task.assignee ? tt("tasks.chooseStart") : tt("tasks.assignThenStart")}</p>
            </EmptyState>
          ) : (
            <ul className="run-list">
              {view.runs.map((r) => (
                <RunRow key={r.id} run={r} />
              ))}
            </ul>
          )}
        </Panel>

        {view.tool_calls.length > 0 && (
          <Panel title={tt("tasks.toolCalls")} flush>
            <ul className="fact-list">
              {view.tool_calls.map((c) => (
                <li key={c.id}>
                  <span className="truncate">
                    <span className="mono">{c.tool}</span> <span className="muted selectable">{c.summary}</span>
                  </span>
                  <span className="faint">
                    {humanize(c.decision)} · {humanize(c.outcome)}
                    {c.error ? ` · ${c.error}` : ""} · {formatClock(c.at)}
                  </span>
                </li>
              ))}
            </ul>
          </Panel>
        )}

        <Panel title={tt("tasks.timeline")} flush>
          {view.timeline.length === 0 ? (
            <EmptyState compact title={tt("tasks.nothingRecorded")} />
          ) : (
            <ol className="timeline">
              {view.timeline.map((t, i) => (
                <li key={`${t.at}-${i}`}>
                  <time className="faint num" dateTime={t.at} title={formatDateTime(t.at)}>
                    {formatRelative(t.at)}
                  </time>
                  <span className="selectable">{t.summary}</span>
                  <span className="faint">{t.actor ? (t.actor.kind === "owner" ? tt("tasks.actorYou") : t.actor.kind === "system" ? tt("tasks.actorSystem") : tt("tasks.actorEmployee")) : ""}</span>
                </li>
              ))}
            </ol>
          )}
        </Panel>
      </MoreOptions>

      {editing && <TaskDialog companyId={task.company} task={task} onClose={() => setEditing(false)} />}
    </>
  );
}

/** Nobody has this task yet: choosing who does it and starting is one step. */
function GiveTask({ people, busy, onGive, onAssign }: { people: readonly { id: string; name: string; title: string }[]; busy: boolean; onGive: (employee: string) => void; onAssign: (employee: string) => void }) {
  const [who, setWho] = useState("");
  if (people.length === 0) return <p className="panel-note muted">{tt("tasks.nobodyToGive")}</p>;
  return (
    <form
      className="task-give"
      onSubmit={(e) => {
        e.preventDefault();
        if (who) onGive(who);
      }}
    >
      <label htmlFor="task-give-who">{tt("tasks.assignTo")}</label>
      <select id="task-give-who" className="select" value={who} onChange={(e) => setWho(e.target.value)}>
        <option value="">{tt("tasks.choosePerson")}</option>
        {people.map((e) => (
          <option key={e.id} value={e.id}>
            {e.name} ({e.title})
          </option>
        ))}
      </select>
      <Button variant="primary" type="submit" icon={Play} busy={busy} why={!who && tt("whyOff.person")}>
        {tt("tasks.assignAndStart")}
      </Button>
      <Button variant="ghost" onClick={() => onAssign(who)} why={!who && tt("whyOff.person")} disabled={busy}>
        {tt("tasks.onlyAssign")}
      </Button>
    </form>
  );
}

function Dependencies({ view, disabled }: { view: TaskView; disabled: boolean }) {
  const client = useQueryClient();
  const task = view.detail.task;
  const all = useTasks({ company: task.company });
  const [adding, setAdding] = useState("");
  const change = useMutation({
    mutationFn: ({ id, add }: { id: string; add: boolean }) => (add ? api.taskAddDependency(task.id, id) : api.taskRemoveDependency(task.id, id)),
    onSuccess: () => {
      setAdding("");
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
    },
  });
  const taken = new Set([task.id, ...view.detail.dependencies.map((d) => d.id), ...view.detail.dependents.map((d) => d.id)]);
  const candidates = (all.data ?? []).filter((t) => !taken.has(t.id) && isOpenTask(t.status));
  const row = (d: TaskSummary, removable: boolean) => (
    <li key={d.id}>
      <Link to={`/tasks/${d.id}`} className="strong-link truncate">
        {d.title}
      </Link>
      <span className="row-actions">
        <TaskStatusMark status={d.status} />
        {removable && <IconButton icon={X} label={tt("tasks.stopDepending", { title: d.title })} disabled={disabled || change.isPending} onClick={() => change.mutate({ id: d.id, add: false })} />}
      </span>
    </li>
  );
  return (
    <Panel title={tt("tasks.dependencies")} flush>
      {change.error && <ErrorState compact error={change.error} title={tt("tasks.dependencyRefused")} />}
      {view.detail.dependencies.length === 0 && view.detail.dependents.length === 0 && <p className="panel-note muted">{tt("tasks.noDependencies")}</p>}
      {view.detail.dependencies.length > 0 && (
        <>
          <h3 className="list-label">{tt("tasks.waitsFor")}</h3>
          <ul className="fact-list">{view.detail.dependencies.map((d) => row(d, true))}</ul>
        </>
      )}
      {view.detail.dependents.length > 0 && (
        <>
          <h3 className="list-label">{tt("tasks.neededBy")}</h3>
          <ul className="fact-list">{view.detail.dependents.map((d) => row(d, false))}</ul>
        </>
      )}
      {!disabled && candidates.length > 0 && (
        <div className="panel-note toolbar">
          <select className="select" aria-label={tt("tasks.waitForLabel")} value={adding} onChange={(e) => setAdding(e.target.value)}>
            <option value="">{tt("tasks.addWaitFor")}</option>
            {candidates.map((t) => (
              <option key={t.id} value={t.id}>
                {t.title}
              </option>
            ))}
          </select>
          <Button size="sm" why={!adding && tt("whyOff.choose")} busy={change.isPending} onClick={() => change.mutate({ id: adding, add: true })}>
            {tt("tasks.addDependency")}
          </Button>
        </div>
      )}
    </Panel>
  );
}

/** One thing the work produced. The app's own report of a run opens that run, by a plain name. */
export function Deliverable({ item }: { item: TaskResult["deliverables"][number] }) {
  const run = item.kind === "run_report" && item.location.startsWith("run:") ? item.location.slice(4) : null;
  if (run) return <Link to={`/agents/${run}`}>{tt("tasks.workReport")}</Link>;
  return (
    <>
      {item.name} <span className="mono faint">{item.location}</span>
    </>
  );
}
