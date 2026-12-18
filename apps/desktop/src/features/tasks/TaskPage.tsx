import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Check, CircleHelp, Pencil, Play, Square, X } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { Avatar, PriorityMark, RiskMark, RunRow, TaskStatusMark } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Panel, Skeleton, Spinner } from "@/components/ui";
import { TASK_STATUSES, api, type TaskStatus, type TaskSummary, type TaskView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatClock, formatDateTime, formatRelative, humanize } from "@/lib/format";
import { useOrgView, useTask, useTasks } from "@/lib/queries";
import { TASK_STATUS, formatDuration, isOpenTask } from "@/lib/work";
import { TaskDialog } from "./TaskDialog";

export function TaskPage() {
  const { taskId } = useParams();
  const task = useTask(taskId ?? null);
  const v = task.data;
  return (
    <Page
      title={v ? v.detail.task.title : "Task"}
      description={v ? `${v.company_name} · created ${formatRelative(v.detail.task.created_at)}` : undefined}
      actions={
        <Link to="/tasks" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>All tasks</span>
        </Link>
      }
    >
      {task.error && <ErrorState error={task.error} title="This task could not be loaded" onRetry={() => void task.refetch()} />}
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
  const org = useOrgView(task.company, false);
  const [editing, setEditing] = useState(false);
  const [failure, setFailure] = useState<{ what: string; error: Error } | null>(null);
  const open = isOpenTask(task.status);
  const activeRun = view.runs.find((r) => r.executing) ?? null;
  const pendingApprovals = view.approvals.filter((a) => a.status === "pending");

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

  const start = () =>
    act.mutate({
      what: "Start work",
      run: () => (task.assignee && (task.status === "backlog" || task.status === "planned") ? api.workAssignAndStart(task.id, task.assignee) : api.workStart(task.id)),
    });

  return (
    <>
      {failure && <ErrorState error={failure.error} title={`${failure.what} was refused`} />}
      {view.last_error && (
        <div className="board-refusal" role="alert">
          <X size={16} aria-hidden />
          <div className="board-refusal-body">
            <strong>The last attempt to work on this task failed</strong>
            <p className="selectable">{view.last_error.message}</p>
            <p className="muted">
              {formatDateTime(view.last_error.at)} · <span className="mono">{view.last_error.code}</span>
            </p>
          </div>
          <Button size="sm" onClick={() => act.mutate({ what: "Dismiss", run: () => api.workDismissError(task.id) })}>
            Dismiss
          </Button>
        </div>
      )}

      <section className="panel">
        <div className="panel-body task-head">
          <div className="task-head-marks">
            <TaskStatusMark status={task.status} />
            <PriorityMark priority={task.priority} />
            <Badge>{humanize(task.category)}</Badge>
            {view.executing && <Spinner label={activeRun ? `${activeRun.employee_name} is working on it` : "Starting"} />}
            {task.status_reason && <span className="muted selectable">{task.status_reason.message}</span>}
          </div>
          <div className="task-head-actions">
            {view.executing ? (
              <Button variant="danger-quiet" icon={Square} disabled={!activeRun || activeRun.stop_requested} busy={act.isPending} onClick={() => activeRun && act.mutate({ what: "Stop", run: () => api.workStop(activeRun.id) })}>
                {activeRun?.stop_requested ? "Stopping after this step" : "Stop"}
              </Button>
            ) : pendingApprovals.length > 0 ? (
              // Held for a decision: continuing is done by deciding, not by a second button.
              <Link to="/reviews" className="btn btn-primary">
                <span>Review the request</span>
              </Link>
            ) : (
              open && (
                <Button variant="primary" icon={Play} onClick={start} busy={act.isPending} disabled={!task.assignee} title={task.assignee ? undefined : "Assign the task to an employee first"}>
                  {view.runs.length > 0 ? "Continue work" : "Start work"}
                </Button>
              )
            )}
            <Button icon={Pencil} onClick={() => setEditing(true)} disabled={!open}>
              Edit
            </Button>
          </div>
        </div>
        <div className="panel-body">
          <dl className="dl">
            <dt>Assigned to</dt>
            <dd className="inline-control">
              {view.assignee && <Avatar name={view.assignee.name} size="sm" />}
              <select
                className="select select-inline"
                aria-label="Assigned to"
                value={task.assignee ?? ""}
                disabled={!open || view.executing || act.isPending}
                onChange={(e) => {
                  // Read now: by the time the request is sent the control shows the saved value again.
                  const employee = e.target.value || null;
                  act.mutate({ what: "Assignment", run: () => api.taskAssign(task.id, employee) });
                }}
              >
                <option value="">Nobody</option>
                {(org.data?.employees ?? [])
                  .filter((r) => r.employee.status !== "retired" || r.employee.id === task.assignee)
                  .map((r) => (
                    <option key={r.employee.id} value={r.employee.id}>
                      {r.employee.name} ({r.employee.title})
                    </option>
                  ))}
              </select>
              {view.assignee && (
                <Link to={`/employees/${view.assignee.id}`} className="link-btn">
                  Profile
                </Link>
              )}
            </dd>
            <dt>Status</dt>
            <dd>
              <select
                className="select select-inline"
                aria-label="Change status"
                value={task.status}
                disabled={view.executing || act.isPending}
                onChange={(e) => {
                  const to = e.target.value as TaskStatus;
                  act.mutate({ what: `Changing status to ${TASK_STATUS[to].label}`, run: () => api.taskTransition(task.id, { to }) });
                }}
              >
                {TASK_STATUSES.map((s) => (
                  <option key={s} value={s}>
                    {TASK_STATUS[s].label}
                  </option>
                ))}
              </select>
            </dd>
            <dt>Due</dt>
            <dd>{task.deadline ? formatDateTime(task.deadline) : <span className="muted">No deadline</span>}</dd>
            <dt>Time in progress</dt>
            <dd className="num">{view.detail.actual_seconds > 0 ? formatDuration(view.detail.actual_seconds) : <span className="muted">Not started</span>}</dd>
            {view.detail.progress.percent != null && view.detail.progress.basis !== "status" && (
              <>
                <dt>Progress</dt>
                <dd className="num">
                  {view.detail.progress.done} of {view.detail.progress.total} {view.detail.progress.basis === "criteria" ? "criteria verified" : "subtasks done"}
                </dd>
              </>
            )}
            {task.progress_note && (
              <>
                <dt>Latest note</dt>
                <dd className="selectable">
                  {task.progress_note.text}{" "}
                  <span className="faint">
                    · {task.progress_note.self_reported ? "reported by the employee, not verified" : "recorded"} {formatRelative(task.progress_note.at)}
                  </span>
                </dd>
              </>
            )}
          </dl>
        </div>
      </section>

      <div className="profile-grid">
        <Panel title="Description">{task.description ? <p className="prose selectable">{task.description}</p> : <p className="muted">No description.</p>}</Panel>
        <Panel title="Acceptance criteria">
          {task.spec.acceptance_criteria.length === 0 ? (
            <p className="muted">None set. Without criteria the task can be completed on the employee's word alone.</p>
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
                      <small className="criteria-state">{problem ? (problem.problem === "failing_evidence" ? "Evidence says it is not met" : "No evidence yet") : "Passing evidence recorded"}</small>
                      {evidence.map((e, j) => (
                        <small key={j} className="criteria-evidence selectable">
                          {humanize(e.kind)} · {e.passed ? "passed" : "failed"} · {e.description}
                        </small>
                      ))}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </Panel>
      </div>

      {task.result && (task.result.summary || task.result.failure) && (
        <Panel title={task.result.failure ? "Result: failed" : "Result"}>
          {task.result.failure && <p className="tone-danger selectable">{task.result.failure.message}</p>}
          {task.result.summary && <p className="prose selectable">{task.result.summary}</p>}
          {task.result.deliverables.length > 0 && (
            <ul className="plain-list">
              {task.result.deliverables.map((d) => (
                <li key={d.location} className="selectable">
                  {d.name} <span className="mono faint">{d.location}</span>
                </li>
              ))}
            </ul>
          )}
        </Panel>
      )}

      {pendingApprovals.length > 0 && (
        <Panel title="Waiting for your approval" flush>
          <ul className="fact-list">
            {pendingApprovals.map((a) => (
              <li key={a.id}>
                <span className="truncate">
                  <span className="mono">{a.tool}</span> <span className="muted selectable">{a.summary}</span>
                </span>
                <span className="row-actions">
                  <RiskMark risk={a.risk} />
                  <Link to="/reviews" className="btn btn-primary btn-sm">
                    <span>Review</span>
                  </Link>
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <Dependencies view={view} disabled={!open} />

      <Panel title="Runs" flush>
        {view.runs.length === 0 ? (
          <EmptyState compact title="Nobody has worked on this yet">
            <p>{task.assignee ? "Choose Start work to put the assignee on it." : "Assign the task, then choose Start work."}</p>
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
        <Panel title="Tool calls" flush>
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

      <Panel title="Timeline" flush>
        {view.timeline.length === 0 ? (
          <EmptyState compact title="Nothing recorded yet" />
        ) : (
          <ol className="timeline">
            {view.timeline.map((t, i) => (
              <li key={`${t.at}-${i}`}>
                <time className="faint num" dateTime={t.at} title={formatDateTime(t.at)}>
                  {formatRelative(t.at)}
                </time>
                <span className="selectable">{t.summary}</span>
                <span className="faint">{t.actor ? (t.actor.kind === "owner" ? "You" : t.actor.kind === "system" ? "System" : "Employee") : ""}</span>
              </li>
            ))}
          </ol>
        )}
      </Panel>

      {editing && <TaskDialog companyId={task.company} task={task} onClose={() => setEditing(false)} />}
    </>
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
        {removable && <IconButton icon={X} label={`Stop depending on "${d.title}"`} disabled={disabled || change.isPending} onClick={() => change.mutate({ id: d.id, add: false })} />}
      </span>
    </li>
  );
  return (
    <Panel title="Dependencies" flush>
      {change.error && <ErrorState compact error={change.error} title="The dependency change was refused" />}
      {view.detail.dependencies.length === 0 && view.detail.dependents.length === 0 && <p className="panel-note muted">This task does not wait on any other, and none waits on it.</p>}
      {view.detail.dependencies.length > 0 && (
        <>
          <h3 className="list-label">Waits for</h3>
          <ul className="fact-list">{view.detail.dependencies.map((d) => row(d, true))}</ul>
        </>
      )}
      {view.detail.dependents.length > 0 && (
        <>
          <h3 className="list-label">Needed by</h3>
          <ul className="fact-list">{view.detail.dependents.map((d) => row(d, false))}</ul>
        </>
      )}
      {!disabled && candidates.length > 0 && (
        <div className="panel-note toolbar">
          <select className="select" aria-label="Task this one should wait for" value={adding} onChange={(e) => setAdding(e.target.value)}>
            <option value="">Add a task to wait for…</option>
            {candidates.map((t) => (
              <option key={t.id} value={t.id}>
                {t.title}
              </option>
            ))}
          </select>
          <Button size="sm" disabled={!adding} busy={change.isPending} onClick={() => change.mutate({ id: adding, add: true })}>
            Add dependency
          </Button>
        </div>
      )}
    </Panel>
  );
}
