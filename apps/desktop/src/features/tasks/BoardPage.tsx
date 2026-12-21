import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ClipboardCheck, Plus, Search, X } from "lucide-react";
import { useCallback, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Avatar, CompanyGate, CompanyPicker, PriorityMark } from "@/components/work";
import { ApplySelect, Button, EmptyState, ErrorState, IconButton, Skeleton, Switch, cx } from "@/components/ui";
import { api, type BoardLane, type ColumnKey, type MoveOutcome, type OverlapNotice, type ReviewWait, type Task } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useCurrentCompany } from "@/lib/company";
import { useAgentRuns, useBoard, useOrgView, useWorkOverlaps, useWorkReviewWaits } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { TASK_STATUS, columnKeyId } from "@/lib/work";
import { TaskDialog } from "./TaskDialog";
import { TaskViewSwitch, useCreateKey } from "./TaskViews";
import { GoalReason } from "@/features/goals/GoalReason";
import { SpendChip } from "./TaskCost";
import { DueMark } from "./DueMark";
import { isChatAnswer, matchesAssignee, matchesText } from "./due";
import { t as tt } from "@/lib/i18n";
import { backendLine, taskTitle } from "@/lib/backendText";
import { failText } from "@/components/LoadProblem";
import { RefusalStep } from "@/components/Refusal";
import { fromBackend } from "@/lib/refusals";

export function BoardPage() {
  const [creating, setCreating] = useState(false);
  useCreateKey(useCallback(() => setCreating(true), []));
  // As on the list: an empty board offers its one button in the middle, not a second one up here.
  const board = useBoard(useCurrentCompany().company?.id ?? null);
  const started = (board.data?.lanes ?? []).some((l) => l.tasks.length > 0);
  return (
    <div className="board-page">
      <header className="page-head board-head">
        <div className="page-head-text">
          <h1>{tt("tasks.boardTitle")}</h1>
          <p className="page-desc">{tt("tasks.boardDesc")}</p>
        </div>
        <div className="page-actions">
          <CompanyPicker />
          {started && (
            <>
              <TaskViewSwitch current="board" />
              <Button variant="primary" icon={Plus} onClick={() => setCreating(true)} aria-keyshortcuts="C" title={tt("tasks.newTaskKey")}>
                {tt("tasks.newTask")}
              </Button>
            </>
          )}
        </div>
      </header>
      <CompanyGate>{(companyId) => <Board companyId={companyId} creating={creating} onCreatingChange={setCreating} />}</CompanyGate>
    </div>
  );
}

interface Refusal {
  title: string;
  message: string;
  details: string[];
  /** What was refused, for the button that helps. */
  error: Error | null;
}

/** aai-tasks `MoveRefusalKind`: the ones the task page puts right. */
function moveRefused(task: Task, outcome: Extract<MoveOutcome, { outcome: "refused" }>): Error | null {
  const code = ({ terminal: "task_closed", dependencies_incomplete: "task_waits", unverified_criteria: "task_unproven", open_subtasks: "subtasks_open", pull_request_not_merged: "pull_request_open", needs_assignee: "task_unassigned" } as const)[outcome.kind];
  if (!code) return null;
  const count = { task_waits: outcome.blocking_tasks.length, task_unproven: outcome.unverified_criteria.length, subtasks_open: outcome.open_subtasks.length }[code as string] ?? 0;
  return fromBackend({ code, message: outcome.message, facts: { task: taskTitle(task.title), count }, about: { task: task.id, company: task.company } });
}

interface DragState {
  task: Task;
  x: number;
  y: number;
  width: number;
  over: string | null;
}

/** Built-in columns follow the app language; the backend's name is used for the rest. */
function laneName({ column }: BoardLane): string {
  return column.builtin && column.key.kind === "core" ? TASK_STATUS[column.key.value].label : column.name;
}

function refusalOf(task: Task, outcome: Extract<MoveOutcome, { outcome: "refused" }>): Refusal {
  const details: string[] = [];
  if (outcome.blocking_tasks.length > 0) details.push(tt("tasks.waitingOn", { list: outcome.blocking_tasks.map((b) => b.title).join(", ") }));
  if (outcome.unverified_criteria.length > 0) details.push(tt("tasks.withoutEvidence", { list: outcome.unverified_criteria.map((c) => c.criterion).join("; ") }));
  if (outcome.open_subtasks.length > 0) details.push(tt("tasks.openSubtasks", { list: outcome.open_subtasks.map((s) => s.title).join(", ") }));
  // The message already names the allowed moves when the transition itself is the problem.
  if (outcome.kind !== "invalid_transition" && outcome.allowed.length > 0) details.push(tt("tasks.canGoTo", { from: TASK_STATUS[outcome.from].label, list: outcome.allowed.map((s) => TASK_STATUS[s].label).join(", ") }));
  const error = moveRefused(task, outcome);
  return { title: tt("tasks.notMoved", { title: task.title }), message: error ? failText(error) : outcome.message, details, error };
}

/** Overlap kinds that mean the task (or one of its writes) is waiting. */
const WAITING_OVERLAPS = new Set<OverlapNotice["kind"]>(["held", "owner_start", "write_held", "delete_refused"]);

function OverlapMark({ notices }: { notices: OverlapNotice[] }) {
  const waiting = notices.some((n) => WAITING_OVERLAPS.has(n.kind));
  const label = notices.some((n) => n.kind === "owner_start") ? tt("tasks.heldForYou") : waiting ? tt("tasks.overlapHeld") : tt("tasks.overlapWarn");
  const reasons = notices.map((n) => backendLine(n.reason)).join("\n");
  return (
    <span className="agent-status agent-status-warn" title={reasons}>
      <span aria-hidden>{label}</span>
      <span className="sr-only">
        {label}: {reasons}
      </span>
    </span>
  );
}

function ReviewBacklogMark({ wait }: { wait: ReviewWait }) {
  const label = tt(wait.cause === "owner_start" ? "tasks.heldForYou" : wait.cause === "start_refused" ? "tasks.heldNotStarted" : "tasks.reviewBacklogHeld");
  const reason =
    wait.cause === "owner_start"
      ? tt("tasks.heldForYouReason")
      : wait.cause === "start_refused"
        ? wait.reason
        : tt("tasks.reviewBacklogReason", { count: wait.waiting_for_review, limit: wait.limit });
  return (
    <span className="agent-status agent-status-warn" title={reason}>
      <span aria-hidden>{label}</span>
      <span className="sr-only">
        {label}: {reason}
      </span>
    </span>
  );
}

/** Tasks held at the emergency stop start only from here, never by themselves. */
function HeldAfterStop({ companyId, count }: { companyId: string; count: number }) {
  const client = useQueryClient();
  const start = useMutation({
    mutationFn: () => api.workStartHeld(companyId),
    onSuccess: (r) => toast("success", tt("tasks.startHeldDone", { started: r.started, waiting: r.still_held })),
    onError: (e) => toast("error", tt("tasks.startHeldFailed"), e),
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.tasks }),
  });
  if (count === 0) return null;
  return (
    <div className="toolbar" role="status">
      <span>{tt("tasks.heldAfterStop", { count })}</span>
      <Button size="sm" busy={start.isPending} onClick={() => start.mutate()}>
        {tt("tasks.startHeld", { count })}
      </Button>
    </div>
  );
}

function Board({ companyId, creating, onCreatingChange }: { companyId: string; creating: boolean; onCreatingChange: (open: boolean) => void }) {
  const client = useQueryClient();
  const board = useBoard(companyId);
  const org = useOrgView(companyId, true);
  const runs = useAgentRuns(companyId);
  const overlaps = useWorkOverlaps(companyId);
  const reviewWaits = useWorkReviewWaits(companyId);
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [interrupt, setInterrupt] = useState<{ task: Task; column: ColumnKey; columnName: string } | null>(null);
  const [drag, setDrag] = useState<DragState | null>(null);
  const [text, setText] = useState("");
  const [assignee, setAssignee] = useState("");
  const [chats, setChats] = useState(false);
  const filtered = text.trim() !== "" || assignee !== "";
  const pointer = useRef<{ id: string; startX: number; startY: number; offsetX: number; offsetY: number; dragging: boolean } | null>(null);
  const suppressClick = useRef(false);

  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const executing = useMemo(() => new Set((runs.data ?? []).filter((r) => r.executing && r.task_id).map((r) => r.task_id as string)), [runs.data]);
  const overlapsByTask = useMemo(() => {
    const byTask = new Map<string, OverlapNotice[]>();
    for (const n of overlaps.data ?? []) byTask.set(n.task_id, [...(byTask.get(n.task_id) ?? []), n]);
    return byTask;
  }, [overlaps.data]);
  const reviewWaitByTask = useMemo(() => new Map((reviewWaits.data ?? []).map((w) => [w.task_id, w])), [reviewWaits.data]);
  // Chat answers are shown in the chat; here only when asked for.
  const chatAnswers = useMemo(() => (board.data?.lanes ?? []).reduce((n, l) => n + l.tasks.filter(isChatAnswer).length, 0), [board.data]);
  const lanes = useMemo(() => (board.data?.lanes ?? []).map((l) => (chats ? l : { ...l, tasks: l.tasks.filter((t) => !isChatAnswer(t)) })), [board.data, chats]);
  const shownTasks = (lane: BoardLane) => (filtered ? lane.tasks.filter((t) => matchesText(t, text) && matchesAssignee(t.assignee, assignee)) : lane.tasks);
  const anyTasks = lanes.some((l) => l.tasks.length > 0);
  const anyShown = !filtered || lanes.some((l) => shownTasks(l).length > 0);
  const laneById = useMemo(() => new Map(lanes.map((l) => [columnKeyId(l.column.key), l])), [lanes]);

  const move = useMutation({
    mutationFn: ({ task, column, confirmed }: { task: Task; column: ColumnKey; columnName: string; confirmed: boolean }) => api.taskMove(task.id, column, confirmed),
    onSuccess: (outcome, { task, column, columnName }) => {
      setInterrupt(null);
      if (outcome.outcome === "refused") {
        // Nothing was changed, so the card is still in its column.
        setRefusal(refusalOf(task, outcome));
      } else if (outcome.outcome === "requires_interrupt") {
        setInterrupt({ task, column, columnName });
      } else {
        setRefusal(null);
        if (outcome.outcome === "moved" && outcome.side_effects.length > 0) toast("info", tt("tasks.movedTo", { column: columnName }), tt("tasks.sideEffects", { count: outcome.side_effects.length }));
      }
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
    },
    onError: (e, { task }) => {
      setInterrupt(null);
      setRefusal({ title: tt("tasks.notMoved", { title: task.title }), message: failText(e), details: [], error: e });
    },
  });

  const requestMove = (task: Task, lane: BoardLane) => {
    const from = lanes.find((l) => l.tasks.some((t) => t.id === task.id));
    if (from && columnKeyId(from.column.key) === columnKeyId(lane.column.key)) return;
    move.mutate({ task, column: lane.column.key, columnName: laneName(lane), confirmed: false });
  };

  // Pointer events rather than HTML5 drag and drop: they behave the same in every webview.
  const onPointerDown = (e: ReactPointerEvent<HTMLElement>, task: Task) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("select, button")) return;
    const rect = e.currentTarget.getBoundingClientRect();
    pointer.current = { id: task.id, startX: e.clientX, startY: e.clientY, offsetX: e.clientX - rect.left, offsetY: e.clientY - rect.top, dragging: false };
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLElement>, task: Task) => {
    const p = pointer.current;
    if (!p || p.id !== task.id) return;
    if (!p.dragging) {
      if (Math.hypot(e.clientX - p.startX, e.clientY - p.startY) < 6) return;
      p.dragging = true;
      // Captured only once a drag has really begun, so a plain click still reaches the link.
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    const under = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>("[data-lane]");
    setDrag({ task, x: e.clientX - p.offsetX, y: e.clientY - p.offsetY, width: e.currentTarget.getBoundingClientRect().width, over: under?.dataset.lane ?? null });
  };
  const onPointerEnd = (e: ReactPointerEvent<HTMLElement>, task: Task, cancelled: boolean) => {
    const p = pointer.current;
    pointer.current = null;
    if (!p || p.id !== task.id) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (!p.dragging) return;
    // The click that follows a drag must not open the task.
    suppressClick.current = true;
    window.setTimeout(() => (suppressClick.current = false), 0);
    const target = drag?.over ? laneById.get(drag.over) : undefined;
    setDrag(null);
    if (!cancelled && target) requestMove(task, target);
  };

  return (
    <>
      {board.error && <ErrorState error={board.error} title={tt("tasks.boardLoadFailed")} onRetry={() => void board.refetch()} />}
      {refusal && (
        <div className="board-refusal" role="alert">
          <AlertTriangle size={16} aria-hidden />
          <div className="board-refusal-body">
            <strong>{refusal.title}</strong>
            <p className="selectable">{refusal.message}</p>
            {refusal.details.map((d) => (
              <p key={d} className="muted selectable">
                {d}
              </p>
            ))}
          </div>
          <RefusalStep error={refusal.error} />
          <IconButton icon={X} label={tt("ui.dismiss")} onClick={() => setRefusal(null)} />
        </div>
      )}
      {board.isPending && (
        <div className="panel">
          <Skeleton lines={5} />
        </div>
      )}
      {board.data && lanes.every((l) => l.tasks.length === 0) && (
        <div className="panel">
          <EmptyState
            icon={ClipboardCheck}
            title={tt("tasks.noTasks")}
            actions={
              <Button variant="primary" icon={Plus} onClick={() => onCreatingChange(true)}>
                {tt("tasks.createFirst")}
              </Button>
            }
          >
            <p>{tt("tasks.noTasksBody")}</p>
          </EmptyState>
        </div>
      )}
      <HeldAfterStop companyId={companyId} count={(reviewWaits.data ?? []).filter((w) => w.cause === "owner_start").length} />
      {board.data && (anyTasks || chatAnswers > 0) && (
        <div className="toolbar board-filters">
          <label className="search">
            <Search size={14} aria-hidden />
            <span className="sr-only">{tt("tasks.search")}</span>
            <input className="input" placeholder={tt("tasks.search")} value={text} onChange={(e) => setText(e.target.value)} />
          </label>
          <select className="select" aria-label={tt("tasks.col.assignee.label")} value={assignee} onChange={(e) => setAssignee(e.target.value)}>
            <option value="">{tt("tasks.anyone")}</option>
            <option value="none">{tt("tasks.unassigned")}</option>
            {(org.data?.employees ?? []).map((r) => (
              <option key={r.employee.id} value={r.employee.id}>
                {r.employee.name}
              </option>
            ))}
          </select>
          {chatAnswers > 0 && <Switch label={tt("tasks.showChatAnswers", { n: chatAnswers })} checked={chats} onChange={setChats} />}
          {filtered && (
            <>
              <Button size="sm" variant="ghost" onClick={() => {
                  setText("");
                  setAssignee("");
                }}>
                {tt("tasks.clearFilters")}
              </Button>
              {!anyShown && (
                <span className="muted" role="status">
                  {tt("tasks.noMatch")}
                </span>
              )}
            </>
          )}
        </div>
      )}
      {board.data && anyTasks && (
        <div className={cx("board", drag && "is-dragging")}>
          {lanes.map((lane) => {
            const laneId = columnKeyId(lane.column.key);
            const cards = shownTasks(lane);
            const count = filtered ? tt("tasks.laneShownOf", { shown: cards.length, count: lane.tasks.length }) : tt("tasks.nTasks", { count: lane.tasks.length });
            return (
              <section key={laneId} className={cx("board-lane", drag?.over === laneId && "is-over")} data-lane={laneId} aria-label={`${laneName(lane)}, ${count}`}>
                <header className="board-lane-head">
                  <h2>{laneName(lane)}</h2>
                  <span className="faint num" title={count}>
                    {filtered ? `${cards.length}/${lane.tasks.length}` : lane.tasks.length}
                  </span>
                </header>
                {cards.length === 0 && <p className="board-lane-empty">{filtered && lane.tasks.length > 0 ? tt("tasks.laneHidden") : drag ? tt("tasks.laneDrop") : tt("tasks.laneEmpty")}</p>}
                <ul className="board-cards">
                  {cards.map((task) => {
                    const criteria = task.spec.acceptance_criteria.length;
                    const evidenced = new Set((task.result?.evidence ?? []).filter((ev) => ev.passed && ev.criterion_index != null).map((ev) => ev.criterion_index)).size;
                    const working = executing.has(task.id);
                    const overlap = overlapsByTask.get(task.id);
                    const reviewWait = reviewWaitByTask.get(task.id);
                    return (
                      <li key={task.id}>
                        <article
                          className={cx("board-card", drag?.task.id === task.id && "is-lifted", working && "is-working")}
                          onPointerDown={(e) => onPointerDown(e, task)}
                          onPointerMove={(e) => onPointerMove(e, task)}
                          onPointerUp={(e) => onPointerEnd(e, task, false)}
                          onPointerCancel={(e) => onPointerEnd(e, task, true)}
                          onClickCapture={(e) => {
                            if (suppressClick.current) {
                              e.preventDefault();
                              e.stopPropagation();
                            }
                          }}
                        >
                          <Link to={`/tasks/${task.id}`} className="board-card-title" draggable={false}>
                            {taskTitle(task.title)}
                          </Link>
                          <GoalReason companyId={companyId} taskId={task.id} />
                          <div className="board-card-meta">
                            <PriorityMark priority={task.priority} />
                            <DueMark deadline={task.deadline} status={task.status} compact />
                            {working && <span className="agent-status agent-status-accent">{tt("tasks.beingWorkedOn")}</span>}
                            {working && <SpendChip taskId={task.id} />}
                            {overlap && <OverlapMark notices={overlap} />}
                            {reviewWait && <ReviewBacklogMark wait={reviewWait} />}
                            {criteria > 0 && (
                              <span className={cx("evidence-mark", evidenced === criteria && "is-complete")} title={tt("tasks.evidenceOf", { done: evidenced, total: criteria })}>
                                <ClipboardCheck size={12} aria-hidden />
                                <span className="num" aria-hidden>
                                  {evidenced}/{criteria}
                                </span>
                                <span className="sr-only">
                                  {tt("tasks.evidenceOf", { done: evidenced, total: criteria })}
                                </span>
                              </span>
                            )}
                          </div>
                          <div className="board-card-foot">
                            {task.assignee ? (
                              <span className="board-card-person">
                                <Avatar id={task.assignee} name={names.get(task.assignee) ?? "?"} size="sm" />
                                <span className="truncate">{names.get(task.assignee) ?? tt("tasks.unknown")}</span>
                              </span>
                            ) : (
                              <span className="muted">{tt("tasks.unassigned")}</span>
                            )}
                            <ApplySelect
                              className="board-move"
                              label={tt("tasks.moveLabel", { title: task.title })}
                              applyLabel={tt("tasks.move")}
                              value=""
                              disabled={move.isPending}
                              onApply={(value) => {
                                const target = laneById.get(value);
                                if (target) requestMove(task, target);
                              }}
                            >
                              <option value="">{tt("tasks.moveEllipsis")}</option>
                              {lanes
                                .filter((l) => columnKeyId(l.column.key) !== laneId)
                                .map((l) => (
                                  <option key={columnKeyId(l.column.key)} value={columnKeyId(l.column.key)}>
                                    {laneName(l)}
                                  </option>
                                ))}
                            </ApplySelect>
                          </div>
                        </article>
                      </li>
                    );
                  })}
                </ul>
              </section>
            );
          })}
        </div>
      )}
      {drag && (
        <div className="board-card board-ghost" style={{ left: drag.x, top: drag.y, width: drag.width }} aria-hidden>
          <span className="board-card-title">{taskTitle(drag.task.title)}</span>
        </div>
      )}
      <ConfirmDialog
        open={interrupt !== null}
        onClose={() => setInterrupt(null)}
        onConfirm={() => interrupt && move.mutate({ ...interrupt, confirmed: true })}
        title={tt("tasks.stopWorkTitle")}
        confirmLabel={tt("tasks.stopAndMove", { column: interrupt?.columnName ?? "" })}
        danger
        busy={move.isPending}
      >
        <p>
          {tt("tasks.stopWorkBody", { name: interrupt?.task.assignee ? (names.get(interrupt.task.assignee) ?? tt("lib.anEmployee")) : tt("lib.anEmployee"), title: interrupt?.task.title ?? "", column: interrupt?.columnName ?? "" })}
        </p>
      </ConfirmDialog>
      {creating && <TaskDialog companyId={companyId} task={null} onClose={() => onCreatingChange(false)} />}
    </>
  );
}
