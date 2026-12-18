import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ListChecks, Plus, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker, PriorityMark, TaskStatusMark } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { PRIORITIES, TASK_STATUSES, api, type Priority, type ProposedAssignment, type Task, type TaskStatus } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative, plural } from "@/lib/format";
import { useAssignmentProposals, useOrgView, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { PRIORITY, TASK_STATUS, isOpenTask, sortTasks, type TaskSort, type TaskSortKey } from "@/lib/work";
import { TaskDialog } from "./TaskDialog";

export function TasksPage() {
  const [creating, setCreating] = useState(false);
  return (
    <Page
      wide
      title="Tasks"
      description="Everything the company has been asked to do. Open a task to start work on it or to see what happened."
      actions={
        <>
          <CompanyPicker />
          <Link to="/board" className="btn btn-secondary">
            <span>Board view</span>
          </Link>
          <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
            New task
          </Button>
        </>
      }
    >
      <CompanyGate>{(companyId) => <TasksBody companyId={companyId} creating={creating} onCreatingChange={setCreating} />}</CompanyGate>
    </Page>
  );
}

type Scope = "open" | "all" | TaskStatus;

const COLUMNS: readonly { key: TaskSortKey; label: string }[] = [
  { key: "title", label: "Task" },
  { key: "status", label: "Status" },
  { key: "priority", label: "Priority" },
  { key: "assignee", label: "Assigned to" },
  { key: "deadline", label: "Due" },
  { key: "updated", label: "Updated" },
];

function TasksBody({ companyId, creating, onCreatingChange }: { companyId: string; creating: boolean; onCreatingChange: (open: boolean) => void }) {
  const navigate = useNavigate();
  const tasks = useTasks({ company: companyId });
  const org = useOrgView(companyId, true);
  const [text, setText] = useState("");
  const [scope, setScope] = useState<Scope>("open");
  const [priority, setPriority] = useState<Priority | "">("");
  const [assignee, setAssignee] = useState("");
  const [sort, setSort] = useState<TaskSort>({ key: "updated", dir: "desc" });

  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const nameOf = (id: string | null) => (id ? (names.get(id) ?? "Unknown") : "");

  const shown = useMemo(() => {
    const needle = text.trim().toLowerCase();
    const filtered = (tasks.data ?? []).filter((t) => {
      if (scope === "open" ? !isOpenTask(t.status) : scope !== "all" && t.status !== scope) return false;
      if (priority && t.priority !== priority) return false;
      if (assignee === "none" ? t.assignee !== null : assignee && t.assignee !== assignee) return false;
      if (needle && !`${t.title} ${t.description}`.toLowerCase().includes(needle)) return false;
      return true;
    });
    return sortTasks(filtered, sort, (id) => (id ? (names.get(id) ?? "") : ""));
  }, [tasks.data, text, scope, priority, assignee, sort, names]);

  const toggleSort = (key: TaskSortKey) => setSort((s) => (s.key === key ? { key, dir: s.dir === "asc" ? "desc" : "asc" } : { key, dir: key === "updated" ? "desc" : "asc" }));

  return (
    <>
      {tasks.error && <ErrorState error={tasks.error} title="Tasks could not be loaded" onRetry={() => void tasks.refetch()} />}
      <Proposals companyId={companyId} tasks={tasks.data ?? []} nameOf={nameOf} />
      <section className="panel">
        <header className="panel-head">
          <div className="toolbar">
            <label className="search">
              <Search size={14} aria-hidden />
              <span className="sr-only">Search tasks</span>
              <input className="input" placeholder="Search tasks" value={text} onChange={(e) => setText(e.target.value)} />
            </label>
            <select className="select" aria-label="Status" value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
              <option value="open">Open tasks</option>
              <option value="all">All tasks</option>
              {TASK_STATUSES.map((s) => (
                <option key={s} value={s}>
                  {TASK_STATUS[s].label}
                </option>
              ))}
            </select>
            <select className="select" aria-label="Priority" value={priority} onChange={(e) => setPriority(e.target.value as Priority | "")}>
              <option value="">Any priority</option>
              {PRIORITIES.map((p) => (
                <option key={p} value={p}>
                  {PRIORITY[p].label}
                </option>
              ))}
            </select>
            <select className="select" aria-label="Assigned to" value={assignee} onChange={(e) => setAssignee(e.target.value)}>
              <option value="">Anyone</option>
              <option value="none">Unassigned</option>
              {(org.data?.employees ?? []).map((r) => (
                <option key={r.employee.id} value={r.employee.id}>
                  {r.employee.name}
                </option>
              ))}
            </select>
          </div>
        </header>
        <div className="panel-body panel-body-flush">
          {tasks.isPending ? (
            <Skeleton lines={5} />
          ) : (tasks.data ?? []).length === 0 ? (
            <EmptyState
              icon={ListChecks}
              title="No tasks yet"
              actions={
                <Button variant="primary" icon={Plus} onClick={() => onCreatingChange(true)}>
                  Create the first task
                </Button>
              }
            >
              <p>A task says what needs doing and how you will know it is done. Assign it to an employee and start work when you are ready.</p>
            </EmptyState>
          ) : shown.length === 0 ? (
            <EmptyState compact title="No tasks match these filters" />
          ) : (
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    {COLUMNS.map((c) => (
                      <th key={c.key} aria-sort={sort.key === c.key ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
                        <button type="button" className="th-sort" onClick={() => toggleSort(c.key)}>
                          {c.label}
                          {sort.key === c.key && (sort.dir === "asc" ? <ArrowUp size={11} aria-hidden /> : <ArrowDown size={11} aria-hidden />)}
                        </button>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {shown.map((t) => (
                    <tr key={t.id} className="is-clickable" onClick={() => navigate(`/tasks/${t.id}`)}>
                      <td>
                        <div className="cell-stack">
                          <Link to={`/tasks/${t.id}`} className="strong-link truncate" onClick={(e) => e.stopPropagation()}>
                            {t.title}
                          </Link>
                          {t.status_reason && <small className="truncate">{t.status_reason.message}</small>}
                        </div>
                      </td>
                      <td>
                        <TaskStatusMark status={t.status} />
                      </td>
                      <td>
                        <PriorityMark priority={t.priority} />
                      </td>
                      <td>{t.assignee ? nameOf(t.assignee) : <span className="muted">Unassigned</span>}</td>
                      <td>{t.deadline ? <span title={formatDateTime(t.deadline)}>{new Date(t.deadline).toLocaleDateString()}</span> : <span className="muted">None</span>}</td>
                      <td className="faint">{formatRelative(t.updated_at)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
        {(tasks.data ?? []).length > 0 && (
          <footer className="table-foot">
            {shown.length} of {plural((tasks.data ?? []).length, "task")}
          </footer>
        )}
      </section>
      {creating && <TaskDialog companyId={companyId} task={null} onClose={() => onCreatingChange(false)} onSaved={(t) => navigate(`/tasks/${t.id}`)} />}
    </>
  );
}

/** The scheduler's suggestions for unassigned work. Nothing is assigned until the owner says so. */
function Proposals({ companyId, tasks, nameOf }: { companyId: string; tasks: readonly Task[]; nameOf: (id: string | null) => string }) {
  const proposals = useAssignmentProposals(companyId);
  const client = useQueryClient();
  const accept = useMutation({
    mutationFn: ({ p, start }: { p: ProposedAssignment; start: boolean }) => (start ? api.workAssignAndStart(p.task, p.employee).then(() => undefined) : api.taskAssign(p.task, p.employee).then(() => undefined)),
    onSuccess: (_r, { start }) => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      toast("success", start ? "Assigned and started" : "Assigned");
    },
    onError: (e) => toast("error", "The assignment was refused", e.message),
  });
  const list = proposals.data ?? [];
  if (list.length === 0) return null;
  const titleOf = (id: string) => tasks.find((t) => t.id === id)?.title ?? "Task";
  return (
    <Panel title="Suggested assignments" flush>
      <ul className="fact-list">
        {list.map((p) => (
          <li key={`${p.task}-${p.employee}`}>
            <span className="truncate">
              <Link to={`/tasks/${p.task}`} className="strong-link">
                {titleOf(p.task)}
              </Link>{" "}
              <span className="muted">
                → {nameOf(p.employee)} · covers {Math.round(p.skill_coverage * 100)}% of the skills needed
                {p.missing_skills.length > 0 ? ` (missing ${p.missing_skills.join(", ")})` : ""} · would have {p.load_after} of {p.max_concurrent_tasks} tasks
              </span>
            </span>
            <span className="row-actions">
              <Button size="sm" onClick={() => accept.mutate({ p, start: false })} disabled={accept.isPending}>
                Assign
              </Button>
              <Button size="sm" variant="primary" onClick={() => accept.mutate({ p, start: true })} disabled={accept.isPending}>
                Assign and start
              </Button>
            </span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
