import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ListChecks, Plus, Search } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker, PriorityMark, TaskStatusMark } from "@/components/work";
import { GapRow } from "@/components/GapRow";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { PRIORITIES, TASK_STATUSES, api, type Priority, type ProposedAssignment, type Task, type TaskStatus } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useAssignmentProposals, useOrgView, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { useWindowedList } from "@/lib/useWindowedList";
import { PRIORITY, TASK_STATUS, isOpenTask, sortTasks, type TaskSort, type TaskSortKey } from "@/lib/work";
import { GuideLink } from "@/features/onboarding/GuideEntry";
import { TaskDialog } from "./TaskDialog";
import { TaskViewSwitch, useCreateKey } from "./TaskViews";
import { DueMark } from "./DueMark";
import { matchesAssignee, matchesText } from "./due";
import { t as tt, localizeFields } from "@/lib/i18n";

export function TasksPage() {
  const [creating, setCreating] = useState(false);
  useCreateKey(useCallback(() => setCreating(true), []));
  return (
    <Page
      wide
      title={tt("tasks.title")}
      description={tt("tasks.description")}
      actions={
        <>
          <CompanyPicker />
          <TaskViewSwitch current="list" />
          <Button variant="primary" icon={Plus} onClick={() => setCreating(true)} aria-keyshortcuts="C" title={tt("tasks.newTaskKey")}>
            {tt("tasks.newTask")}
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
for (const c of COLUMNS) localizeFields(c, `tasks.col.${c.key}`, ["label"]);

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
  const nameOf = (id: string | null) => (id ? (names.get(id) ?? tt("tasks.unknown")) : "");

  const shown = useMemo(() => {
    const filtered = (tasks.data ?? []).filter((t) => {
      if (scope === "open" ? !isOpenTask(t.status) : scope !== "all" && t.status !== scope) return false;
      if (priority && t.priority !== priority) return false;
      return matchesAssignee(t.assignee, assignee) && matchesText(t, text);
    });
    return sortTasks(filtered, sort, (id) => (id ? (names.get(id) ?? "") : ""));
  }, [tasks.data, text, scope, priority, assignee, sort, names]);
  // The backend has no paging for tasks (TaskFilter has no limit), so long lists are windowed here.
  const win = useWindowedList({ count: shown.length, estimatedRowHeight: 48 });

  const filtered = text.trim() !== "" || scope !== "open" || priority !== "" || assignee !== "";
  const clearFilters = () => {
    setText("");
    setScope("open");
    setPriority("");
    setAssignee("");
  };

  const toggleSort = (key: TaskSortKey) => setSort((s) => (s.key === key ? { key, dir: s.dir === "asc" ? "desc" : "asc" } : { key, dir: key === "updated" ? "desc" : "asc" }));

  return (
    <>
      {tasks.error && <ErrorState error={tasks.error} title={tt("tasks.loadFailed")} onRetry={() => void tasks.refetch()} />}
      <Proposals companyId={companyId} tasks={tasks.data ?? []} nameOf={nameOf} />
      <section className="panel">
        <header className="panel-head">
          <div className="toolbar">
            <label className="search">
              <Search size={14} aria-hidden />
              <span className="sr-only">{tt("tasks.search")}</span>
              <input className="input" placeholder={tt("tasks.search")} value={text} onChange={(e) => setText(e.target.value)} />
            </label>
            <select className="select" aria-label={tt("tasks.col.status.label")} value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
              <option value="open">{tt("tasks.openTasks")}</option>
              <option value="all">{tt("tasks.allTasks")}</option>
              {TASK_STATUSES.map((s) => (
                <option key={s} value={s}>
                  {TASK_STATUS[s].label}
                </option>
              ))}
            </select>
            <select className="select" aria-label={tt("tasks.col.priority.label")} value={priority} onChange={(e) => setPriority(e.target.value as Priority | "")}>
              <option value="">{tt("tasks.anyPriority")}</option>
              {PRIORITIES.map((p) => (
                <option key={p} value={p}>
                  {PRIORITY[p].label}
                </option>
              ))}
            </select>
            <select className="select" aria-label={tt("tasks.col.assignee.label")} value={assignee} onChange={(e) => setAssignee(e.target.value)}>
              <option value="">{tt("tasks.anyone")}</option>
              <option value="none">{tt("tasks.unassigned")}</option>
              {(org.data?.employees ?? []).map((r) => (
                <option key={r.employee.id} value={r.employee.id}>
                  {r.employee.name}
                </option>
              ))}
            </select>
            {filtered && (
              <Button size="sm" variant="ghost" onClick={clearFilters}>
                {tt("tasks.clearFilters")}
              </Button>
            )}
          </div>
        </header>
        <div className="panel-body panel-body-flush">
          {tasks.isPending ? (
            <Skeleton lines={5} />
          ) : (tasks.data ?? []).length === 0 ? (
            <EmptyState
              icon={ListChecks}
              title={tt("tasks.noTasks")}
              actions={
                <>
                  <Button variant="primary" icon={Plus} onClick={() => onCreatingChange(true)}>
                    {tt("tasks.createFirst")}
                  </Button>
                  <GuideLink>{tt("tasks.suggestFirst")}</GuideLink>
                </>
              }
            >
              <p>{tt("tasks.noTasksBody")}</p>
            </EmptyState>
          ) : shown.length === 0 ? (
            <EmptyState
              compact
              title={filtered ? tt("tasks.noMatch") : tt("tasks.noOpen")}
              actions={
                <Button size="sm" onClick={filtered ? clearFilters : () => setScope("all")}>
                  {filtered ? tt("tasks.clearFilters") : tt("tasks.showAll")}
                </Button>
              }
            >
              {!filtered && <p>{tt("tasks.noOpenBody")}</p>}
            </EmptyState>
          ) : (
            <div className="table-wrap">
              <table aria-label={tt("tasks.title")} className="table">
                <thead>
                  <tr>
                    {COLUMNS.map((c) => (
                      <th scope="col" key={c.key} aria-sort={sort.key === c.key ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
                        <button type="button" className="th-sort" onClick={() => toggleSort(c.key)}>
                          {c.label}
                          {sort.key === c.key && (sort.dir === "asc" ? <ArrowUp size={11} aria-hidden /> : <ArrowDown size={11} aria-hidden />)}
                        </button>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody ref={win.ref} {...win.focusProps}>
                  {win.slots.map((s) => {
                    if (s.kind === "gap") return <GapRow key={s.key} size={s.size} span={COLUMNS.length} />;
                    const t = shown[s.index];
                    if (!t) return null;
                    return (
                    <tr key={t.id} data-index={s.index} className="is-clickable" onClick={() => navigate(`/tasks/${t.id}`)}>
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
                      <td>{t.assignee ? nameOf(t.assignee) : <span className="muted">{tt("tasks.unassigned")}</span>}</td>
                      <td>
                        <DueMark deadline={t.deadline} status={t.status} />
                      </td>
                      <td className="faint">{formatRelative(t.updated_at)}</td>
                    </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
        {(tasks.data ?? []).length > 0 && (
          <footer className="table-foot">
            {tt("tasks.shownOf", { shown: shown.length, count: (tasks.data ?? []).length })}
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
      toast("success", start ? tt("tasks.assignedStarted") : tt("tasks.assigned"));
    },
    onError: (e) => toast("error", tt("tasks.assignRefused"), e.message),
  });
  const list = proposals.data ?? [];
  if (list.length === 0) return null;
  const titleOf = (id: string) => tasks.find((t) => t.id === id)?.title ?? tt("ui.task");
  return (
    <Panel title={tt("tasks.suggested")} flush>
      <ul className="fact-list">
        {list.map((p) => (
          <li key={`${p.task}-${p.employee}`}>
            <span className="truncate">
              <Link to={`/tasks/${p.task}`} className="strong-link">
                {titleOf(p.task)}
              </Link>{" "}
              <span className="muted">
                → {nameOf(p.employee)} · {tt("tasks.covers", { pct: Math.round(p.skill_coverage * 100) })}
                {p.missing_skills.length > 0 ? ` ${tt("tasks.missing", { list: p.missing_skills.join(", ") })}` : ""} · {tt("tasks.wouldHave", { load: p.load_after, max: p.max_concurrent_tasks })}
              </span>
            </span>
            <span className="row-actions">
              <Button size="sm" onClick={() => accept.mutate({ p, start: false })} disabled={accept.isPending}>
                {tt("tasks.assign")}
              </Button>
              <Button size="sm" variant="primary" onClick={() => accept.mutate({ p, start: true })} disabled={accept.isPending}>
                {tt("tasks.assignAndStart")}
              </Button>
            </span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
