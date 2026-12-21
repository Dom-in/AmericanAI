import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ListChecks, Plus, Search, SlidersHorizontal } from "lucide-react";
import { useCallback, useId, useMemo, useState } from "react";
import { Link, useNavigate } from "react-router";
import { Avatar, CompanyGate, CompanyPicker, PriorityMark, TaskStatusMark } from "@/components/work";
import { GapRow } from "@/components/GapRow";
import { Button, EmptyState, ErrorState, Page, Section, Segmented, Skeleton, Switch } from "@/components/ui";
import { PRIORITIES, TASK_STATUSES, api, type Priority, type ProposedAssignment, type Task, type TaskStatus } from "@/lib/api";
import { useCurrentCompany } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { backendLine, taskTitle, taskWaits } from "@/lib/backendText";
import { formatRelative } from "@/lib/format";
import { useAssignmentProposals, useOrgView, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { useWindowedList } from "@/lib/useWindowedList";
import { PRIORITY, TASK_STATUS, sortTasks, type TaskSort, type TaskSortKey } from "@/lib/work";
import { GuideLink } from "@/features/onboarding/GuideEntry";
import { TaskDialog } from "./TaskDialog";
import { TaskViewSwitch, useCreateKey } from "./TaskViews";
import { DueMark } from "./DueMark";
import { isChatAnswer, matchesAssignee, matchesScope, matchesText, type TaskScope } from "./due";
import { t as tt, localizeFields } from "@/lib/i18n";

export function TasksPage() {
  const [creating, setCreating] = useState(false);
  useCreateKey(useCallback(() => setCreating(true), []));
  // While there are no tasks the empty state holds the one button, so the header stays quiet.
  const { company } = useCurrentCompany();
  const tasks = useTasks({ company: company?.id ?? null }, company != null);
  const started = (tasks.data ?? []).length > 0;
  return (
    <Page
      wide
      title={tt("tasks.title")}
      description={tt("tasks.description")}
      actions={
        <>
          <CompanyPicker />
          {started && (
            <>
              <TaskViewSwitch current="list" />
              <Button variant="primary" icon={Plus} onClick={() => setCreating(true)} aria-keyshortcuts="C" title={tt("tasks.newTaskKey")}>
                {tt("tasks.newTask")}
              </Button>
            </>
          )}
        </>
      }
    >
      <CompanyGate>{(companyId) => <TasksBody companyId={companyId} creating={creating} onCreatingChange={setCreating} />}</CompanyGate>
    </Page>
  );
}

const COLUMNS: readonly { key: TaskSortKey; label: string }[] = [
  { key: "title", label: "Task" },
  { key: "status", label: "Status" },
  { key: "assignee", label: "Assigned to" },
  { key: "priority", label: "Priority" },
  { key: "deadline", label: "Due" },
  { key: "updated", label: "Updated" },
];
for (const c of COLUMNS) localizeFields(c, `tasks.col.${c.key}`, ["label"]);

function TasksBody({ companyId, creating, onCreatingChange }: { companyId: string; creating: boolean; onCreatingChange: (open: boolean) => void }) {
  const navigate = useNavigate();
  const tasks = useTasks({ company: companyId });
  const org = useOrgView(companyId, true);
  const [text, setText] = useState("");
  const [scope, setScope] = useState<TaskScope>("open");
  const [status, setStatus] = useState<TaskStatus | "">("");
  const [filtersOpen, setFiltersOpen] = useState(false);
  const filtersId = useId();
  const [priority, setPriority] = useState<Priority | "">("");
  const [assignee, setAssignee] = useState("");
  const [sort, setSort] = useState<TaskSort>({ key: "updated", dir: "desc" });
  const [chats, setChats] = useState(false);
  const all = useMemo(() => tasks.data ?? [], [tasks.data]);
  const chatAnswers = useMemo(() => all.filter(isChatAnswer).length, [all]);
  const listed = useMemo(() => (chats ? all : all.filter((t) => !isChatAnswer(t))), [all, chats]);

  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const nameOf = (id: string | null) => (id ? (names.get(id) ?? tt("tasks.unknown")) : "");

  const shown = useMemo(() => {
    const filtered = listed.filter((t) => {
      if (!matchesScope(t.status, scope) || (status && t.status !== status)) return false;
      if (priority && t.priority !== priority) return false;
      return matchesAssignee(t.assignee, assignee) && matchesText(t, text);
    });
    return sortTasks(filtered, sort, (id) => (id ? (names.get(id) ?? "") : ""));
  }, [listed, text, scope, status, priority, assignee, sort, names]);
  // The backend has no paging for tasks (TaskFilter has no limit), so long lists are windowed here.
  const win = useWindowedList({ count: shown.length, estimatedRowHeight: 48 });

  const extraFilters = [status, priority, assignee].filter(Boolean).length;
  const filtered = text.trim() !== "" || scope !== "open" || extraFilters > 0;
  const clearFilters = () => {
    setText("");
    setScope("open");
    setStatus("");
    setPriority("");
    setAssignee("");
  };

  const toggleSort = (key: TaskSortKey) => setSort((s) => (s.key === key ? { key, dir: s.dir === "asc" ? "desc" : "asc" } : { key, dir: key === "updated" ? "desc" : "asc" }));

  return (
    <>
      {tasks.error && <ErrorState error={tasks.error} title={tt("tasks.loadFailed")} onRetry={() => void tasks.refetch()} />}
      <Proposals companyId={companyId} tasks={tasks.data ?? []} nameOf={nameOf} />
      <section className="task-list" aria-label={tt("tasks.title")}>
        {all.length > 0 && (
          <div className="task-tools">
            <div className="toolbar">
              <label className="search">
                <Search size={14} aria-hidden />
                <span className="sr-only">{tt("tasks.search")}</span>
                <input className="input" placeholder={tt("tasks.search")} value={text} onChange={(e) => setText(e.target.value)} />
              </label>
              <Segmented<TaskScope>
                label={tt("tasks.scopeLabel")}
                value={scope}
                options={[
                  { value: "open", label: tt("tasks.scopeOpen") },
                  { value: "finished", label: tt("tasks.scopeFinished") },
                  { value: "all", label: tt("tasks.scopeAll") },
                ]}
                onChange={(next) => {
                  setScope(next);
                  // A status outside the chosen group would always show an empty list.
                  if (status && !matchesScope(status, next)) setStatus("");
                }}
              />
              <Button variant="ghost" icon={SlidersHorizontal} onClick={() => setFiltersOpen((o) => !o)} aria-expanded={filtersOpen} aria-controls={filtersId}>
                {extraFilters > 0 ? tt("tasks.filtersOn", { n: extraFilters }) : tt("tasks.filters")}
              </Button>
              {chatAnswers > 0 && <Switch label={tt("tasks.showChatAnswers", { n: chatAnswers })} checked={chats} onChange={setChats} />}
              {filtered && (
                <Button variant="ghost" onClick={clearFilters}>
                  {tt("tasks.clearFilters")}
                </Button>
              )}
            </div>
            <div className="toolbar" id={filtersId} hidden={!filtersOpen}>
              <select
                className="select"
                aria-label={tt("tasks.col.status.label")}
                value={status}
                onChange={(e) => {
                  const next = e.target.value as TaskStatus | "";
                  setStatus(next);
                  if (next && !matchesScope(next, scope)) setScope("all");
                }}
              >
                <option value="">{tt("tasks.anyStatus")}</option>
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
            </div>
          </div>
        )}
        <div className="task-list-body">
          {tasks.isPending ? (
            <Skeleton lines={5} />
          ) : tasks.error ? null : listed.length === 0 ? (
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
                            {taskTitle(t.title)}
                          </Link>
                          {t.status_reason && <small className="truncate" title={backendLine(t.status_reason.message, taskWaits(t.status))}>{backendLine(t.status_reason.message, taskWaits(t.status))}</small>}
                        </div>
                      </td>
                      <td>
                        <TaskStatusMark status={t.status} />
                      </td>
                      <td>
                        {t.assignee ? (
                          <span className="person-cell">
                            <Avatar id={t.assignee} name={nameOf(t.assignee)} size="sm" />
                            <span className="truncate">{nameOf(t.assignee)}</span>
                          </span>
                        ) : (
                          <span className="muted">{tt("tasks.unassigned")}</span>
                        )}
                      </td>
                      <td>{t.priority === "normal" ? <span className="faint">{PRIORITY.normal.label}</span> : <PriorityMark priority={t.priority} />}</td>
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
        {listed.length > 0 && (
          <footer className="task-list-foot faint">
            {tt("tasks.shownOf", { shown: shown.length, count: listed.length })}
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
    <Section title={tt("tasks.suggested")} className="task-suggestions">
      <ul className="fact-list">
        {list.map((p) => (
          <li key={`${p.task}-${p.employee}`}>
            <span className="truncate">
              <Link to={`/tasks/${p.task}`} className="strong-link">
                {titleOf(p.task)}
              </Link>{" "}
              <small className="muted task-suggestion-why">
                {tt("tasks.suggestedFor", { name: nameOf(p.employee) })} · {tt("tasks.covers", { pct: Math.round(p.skill_coverage * 100) })}
                {p.missing_skills.length > 0 ? ` ${tt("tasks.missing", { list: p.missing_skills.join(", ") })}` : ""} · {tt("tasks.wouldHave", { load: p.load_after, max: p.max_concurrent_tasks })}
              </small>
            </span>
            <span className="row-actions">
              <Button size="sm" onClick={() => accept.mutate({ p, start: false })} disabled={accept.isPending}>
                {tt("tasks.assign")}
              </Button>
              <Button size="sm" onClick={() => accept.mutate({ p, start: true })} disabled={accept.isPending}>
                {tt("tasks.assignAndStart")}
              </Button>
            </span>
          </li>
        ))}
      </ul>
    </Section>
  );
}
