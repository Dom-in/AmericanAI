import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowLeft, Flag, ListChecks, Pencil, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { PriorityMark, TaskStatusMark } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Metric, Page, Panel, Skeleton, Status } from "@/components/ui";
import { projectsApi, type ProjectStatus, type ProjectView } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { MILESTONE_STATUS, PROJECT_NEXT, PROJECT_STATUS, describeCompletion, inProgressSplit } from "@/lib/projects";
import { useOrgView, useProject } from "@/lib/queries";
import { TASK_STATUS } from "@/lib/work";
import { TaskDialog } from "@/features/tasks/TaskDialog";
import { MilestoneDialog, ProjectDialog } from "./ProjectDialogs";
import { MergeRuleSwitch } from "@/features/merged-done/MergedDone";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { t as tt, tr } from "@/lib/i18n";

export function ProjectPage() {
  const { projectId } = useParams();
  const project = useProject(projectId ?? null);
  const v = project.data;
  return (
    <Page
      wide
      title={v ? v.dashboard.project.name : tt("projects.project")}
      description={v ? tt("projects.createdUpdated", { created: formatRelative(v.dashboard.project.created_at), updated: formatRelative(v.dashboard.project.updated_at) }) : undefined}
      actions={
        <Link to="/projects" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>{tt("projects.allProjects")}</span>
        </Link>
      }
    >
      {project.error && <ErrorState error={project.error} title={tt("projects.loadFailed")} onRetry={() => void project.refetch()} />}
      {project.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {v && <ProjectBody view={v} />}
    </Page>
  );
}

function ProjectBody({ view }: { view: ProjectView }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const { project, progress, milestones } = view.dashboard;
  const org = useOrgView(project.company, true);
  const [editing, setEditing] = useState(false);
  const [addingMilestone, setAddingMilestone] = useState(false);
  const [addingTask, setAddingTask] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);

  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const titles = useMemo(() => new Map(view.tasks.map((t) => [t.id, t.title])), [view.tasks]);
  const milestoneName = useMemo(() => new Map(milestones.map((m) => [m.milestone.id, m.milestone.name])), [milestones]);

  const setStatus = useMutation({
    mutationFn: (status: ProjectStatus) => projectsApi.projectSetStatus(project.id, status),
    onSuccess: () => {
      setConfirmCancel(false);
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
    },
  });
  const changeStatus = (status: ProjectStatus) => (status === "cancelled" ? setConfirmCancel(true) : setStatus.mutate(status));
  const next = PROJECT_NEXT[project.status];
  const c = progress.counts;
  const split = inProgressSplit(c);

  return (
    <>
      {setStatus.error && <ErrorState error={setStatus.error} title={tt("projects.statusRefused")} />}
      <section className="panel">
        <div className="panel-body task-head">
          <div className="task-head-marks">
            <Status tone={PROJECT_STATUS[project.status].tone}>{PROJECT_STATUS[project.status].label}</Status>
            <span className="muted">{PROJECT_STATUS[project.status].meaning}</span>
          </div>
          <div className="task-head-actions">
            {next.length > 0 && (
              <select
                className="select"
                aria-label={tt("projects.changeStatus")}
                value=""
                disabled={setStatus.isPending}
                onChange={(e) => {
                  // Read now: the control shows its placeholder again once React re-renders.
                  const status = e.target.value as ProjectStatus;
                  if (status) changeStatus(status);
                }}
              >
                <option value="">{tt("projects.changeStatusEllipsis")}</option>
                {next.map((s) => (
                  <option key={s} value={s}>
                    {PROJECT_STATUS[s].label}
                  </option>
                ))}
              </select>
            )}
            <Button icon={Pencil} onClick={() => setEditing(true)} why={project.status === "cancelled" && tt("whyOff.projectOver")}>
              {tt("common.edit")}
            </Button>
          </div>
        </div>
        {(project.description || project.objectives.length > 0) && (
          <div className="panel-body">
            {project.description && <p className="selectable prose">{project.description}</p>}
            {project.objectives.length > 0 && (
              <>
                <h3 className="list-label list-label-flush">{tt("projects.objectives")}</h3>
                <ul className="plain-list selectable">
                  {project.objectives.map((o, i) => (
                    <li key={i}>{o}</li>
                  ))}
                </ul>
              </>
            )}
          </div>
        )}
      </section>

      {view.tasks.length > 0 && (
        <div className="metric-strip" aria-label={tt("projects.progress")}>
          <Metric label={tt("projects.progress")} value={describeCompletion(progress.completion)} note={progress.completion?.basis === "effort" ? tt("projects.weightedByEffort") : tt("projects.countedInTasks")} />
          <Metric label={tt("companies.openTasks")} value={String(c.remaining)} note={view.dashboard.unassigned_open > 0 ? tt("projects.nUnassigned", { count: view.dashboard.unassigned_open }) : tt("projects.allAssigned")} tone={view.dashboard.unassigned_open > 0 ? "warn" : undefined} />
          <Metric label={tt("projects.inFlight")} value={String(split.working)} note={split.waiting > 0 ? tt("projects.waitingToStart", { count: split.waiting }) : undefined} />
          <Metric label={tt("projects.blockedOrFailed")} value={String(c.blocked + c.failed)} tone={c.blocked + c.failed > 0 ? "danger" : undefined} />
          <Metric label={tt("projects.overdue")} value={String(c.overdue)} tone={c.overdue > 0 ? "warn" : undefined} />
        </div>
      )}

      {progress.risks.length > 0 && (
        <Panel title={tt("projects.risksCount", { count: progress.risks.length })} flush>
          <ul className="fact-list">
            {progress.risks.map((r, i) => (
              <li key={`${r.task}-${i}`}>
                <span className="truncate">
                  <AlertTriangle size={13} aria-hidden className={r.severity === "high" ? "text-danger" : "text-warn"} />{" "}
                  <Link to={`/tasks/${r.task}`} className="strong-link">
                    {titles.get(r.task) ?? tt("projects.task")}
                  </Link>{" "}
                  <span className="muted selectable">{r.message}</span>
                </span>
                <Badge tone={r.severity === "high" ? "danger" : "warn"}>{tr(`planning.severity.${r.severity}`, r.severity)}</Badge>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <Panel
        title={tt("projects.tasksCount", { count: view.tasks.length })}
        flush
        actions={
          <Button size="sm" variant="primary" icon={Plus} onClick={() => setAddingTask(true)} why={(project.status === "cancelled" || project.status === "completed") && tt("whyOff.projectOver")}>
            {tt("projects.newTask")}
          </Button>
        }
      >
        {view.tasks.length === 0 ? (
          <EmptyState compact icon={ListChecks} title={tt("projects.noTasksYet")}>
            <p>{tt("projects.noTasksYetBody")}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table aria-label={tt("projects.projectTasks")} className="table">
              <thead>
                <tr>
                  <th scope="col">{tt("projects.task")}</th>
                  <th scope="col">{tt("projects.col.status")}</th>
                  <th scope="col">{tt("projects.col.priority")}</th>
                  <th scope="col">{tt("projects.col.milestone")}</th>
                  <th scope="col">{tt("projects.col.assignedTo")}</th>
                  <th scope="col">{tt("projects.col.updated")}</th>
                </tr>
              </thead>
              <tbody>
                {view.tasks.map((t) => (
                  <tr key={t.id} className="is-clickable" onClick={() => navigate(`/tasks/${t.id}`)}>
                    <td>
                      <Link to={`/tasks/${t.id}`} className="strong-link truncate" onClick={(e) => e.stopPropagation()}>
                        {t.title}
                      </Link>
                    </td>
                    <td>
                      <TaskStatusMark status={t.status} />
                    </td>
                    <td>
                      <PriorityMark priority={t.priority} />
                    </td>
                    <td>{t.milestone ? (milestoneName.get(t.milestone) ?? tt("projects.otherMilestone")) : <span className="muted">{tt("tasks.none")}</span>}</td>
                    <td>{t.assignee ? (names.get(t.assignee) ?? tt("projects.unknown")) : <span className="muted">{tt("tasks.unassigned")}</span>}</td>
                    <td className="faint">{formatRelative(t.updated_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title={tt("projects.milestones")}
        flush
        actions={
          <Button size="sm" icon={Plus} onClick={() => setAddingMilestone(true)} why={project.status === "cancelled" && tt("whyOff.projectOver")}>
            {tt("projects.addMilestone")}
          </Button>
        }
      >
        {milestones.length === 0 ? (
          <EmptyState compact icon={Flag} title={tt("projects.noMilestones")}>
            <p>{tt("projects.noMilestonesBody")}</p>
          </EmptyState>
        ) : (
          <ul className="fact-list">
            {milestones.map((m) => (
              <li key={m.milestone.id}>
                <span className="cell-stack">
                  <strong className="truncate">{m.milestone.name}</strong>
                  <small className="muted">
                    {describeCompletion(m.completion)}
                    {m.milestone.due_date ? ` · ${tt("projects.dueOn", { date: formatDateTime(m.milestone.due_date) })}` : ""}
                  </small>
                </span>
                <span className="link-row-end">
                  {m.overdue && <Badge tone="warn">{tt("projects.overdue")}</Badge>}
                  <Status tone={MILESTONE_STATUS[m.milestone.status].tone}>{MILESTONE_STATUS[m.milestone.status].label}</Status>
                </span>
              </li>
            ))}
          </ul>
        )}
      </Panel>

      {view.dashboard.recent_changes.length > 0 && (
        <MoreOptions label={tt("projects.recentChanges")}>
          <Panel flush>
            <ul className="fact-list">
              {view.dashboard.recent_changes.map((h) => (
                <li key={h.seq}>
                  <span className="truncate">
                    <Link to={`/tasks/${h.task}`} className="strong-link">
                      {titles.get(h.task) ?? tt("projects.task")}
                    </Link>{" "}
                    <span className="muted">
                      {h.from ? `${TASK_STATUS[h.from].label} → ` : ""}
                      {TASK_STATUS[h.to].label}
                      {h.reason ? `: ${h.reason}` : ""}
                    </span>
                  </span>
                  <span className="faint" title={formatDateTime(h.at)}>
                    {formatRelative(h.at)}
                  </span>
                </li>
              ))}
            </ul>
          </Panel>
        </MoreOptions>
      )}

      <MoreOptions label={tt("mergedDone.cardTitle")}>
        <MergeRuleSwitch projectId={project.id} />
      </MoreOptions>

      {editing && <ProjectDialog companyId={project.company} project={project} onClose={() => setEditing(false)} />}
      {addingMilestone && <MilestoneDialog projectId={project.id} onClose={() => setAddingMilestone(false)} />}
      {addingTask && (
        <TaskDialog
          companyId={project.company}
          task={null}
          project={{ id: project.id, name: project.name, milestones: milestones.map((m) => ({ id: m.milestone.id, name: m.milestone.name })) }}
          onClose={() => setAddingTask(false)}
        />
      )}
      <ConfirmDialog open={confirmCancel} onClose={() => setConfirmCancel(false)} onConfirm={() => setStatus.mutate("cancelled")} title={tt("projects.cancelTitle")} confirmLabel={tt("projects.cancelProject")} danger busy={setStatus.isPending}>
        <p>{tt("projects.cancelBody", { count: c.remaining })}</p>
      </ConfirmDialog>
    </>
  );
}
