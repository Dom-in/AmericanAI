import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowLeft, Flag, ListChecks, Pencil, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { PriorityMark, TaskStatusMark } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Metric, Page, Panel, Skeleton, Status } from "@/components/ui";
import { projectsApi, type ProjectStatus, type ProjectView } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative, plural } from "@/lib/format";
import { MILESTONE_STATUS, PROJECT_NEXT, PROJECT_STATUS, describeCompletion } from "@/lib/projects";
import { useOrgView, useProject } from "@/lib/queries";
import { TASK_STATUS } from "@/lib/work";
import { TaskDialog } from "@/features/tasks/TaskDialog";
import { MilestoneDialog, ProjectDialog } from "./ProjectDialogs";

export function ProjectPage() {
  const { projectId } = useParams();
  const project = useProject(projectId ?? null);
  const v = project.data;
  return (
    <Page
      wide
      title={v ? v.dashboard.project.name : "Project"}
      description={v ? `Created ${formatRelative(v.dashboard.project.created_at)} · updated ${formatRelative(v.dashboard.project.updated_at)}` : undefined}
      actions={
        <Link to="/projects" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>All projects</span>
        </Link>
      }
    >
      {project.error && <ErrorState error={project.error} title="This project could not be loaded" onRetry={() => void project.refetch()} />}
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

  return (
    <>
      {setStatus.error && <ErrorState error={setStatus.error} title="The status change was refused" />}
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
                aria-label="Change status"
                value=""
                disabled={setStatus.isPending}
                onChange={(e) => {
                  // Read now: the control shows its placeholder again once React re-renders.
                  const status = e.target.value as ProjectStatus;
                  if (status) changeStatus(status);
                }}
              >
                <option value="">Change status…</option>
                {next.map((s) => (
                  <option key={s} value={s}>
                    {PROJECT_STATUS[s].label}
                  </option>
                ))}
              </select>
            )}
            <Button icon={Pencil} onClick={() => setEditing(true)} disabled={project.status === "cancelled"}>
              Edit
            </Button>
          </div>
        </div>
        {(project.description || project.objectives.length > 0) && (
          <div className="panel-body">
            {project.description && <p className="selectable prose">{project.description}</p>}
            {project.objectives.length > 0 && (
              <>
                <h3 className="list-label list-label-flush">Objectives</h3>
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

      <div className="metric-strip" aria-label="Progress">
        <Metric label="Progress" value={describeCompletion(progress.completion)} note={progress.completion?.basis === "effort" ? "weighted by estimated effort" : "counted in tasks; cancelled tasks are left out"} />
        <Metric label="Open tasks" value={String(c.remaining)} note={view.dashboard.unassigned_open > 0 ? `${view.dashboard.unassigned_open} with nobody assigned` : "all assigned"} tone={view.dashboard.unassigned_open > 0 ? "warn" : undefined} />
        <Metric label="In flight" value={String(c.in_flight)} />
        <Metric label="Blocked or failed" value={String(c.blocked + c.failed)} tone={c.blocked + c.failed > 0 ? "danger" : undefined} />
        <Metric label="Overdue" value={String(c.overdue)} tone={c.overdue > 0 ? "warn" : undefined} />
      </div>

      {progress.risks.length > 0 && (
        <Panel title={`Risks (${progress.risks.length})`} flush>
          <ul className="fact-list">
            {progress.risks.map((r, i) => (
              <li key={`${r.task}-${i}`}>
                <span className="truncate">
                  <AlertTriangle size={13} aria-hidden className={r.severity === "high" ? "text-danger" : "text-warn"} />{" "}
                  <Link to={`/tasks/${r.task}`} className="strong-link">
                    {titles.get(r.task) ?? "Task"}
                  </Link>{" "}
                  <span className="muted selectable">{r.message}</span>
                </span>
                <Badge tone={r.severity === "high" ? "danger" : "warn"}>{r.severity}</Badge>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <Panel
        title="Milestones"
        flush
        actions={
          <Button size="sm" icon={Plus} onClick={() => setAddingMilestone(true)} disabled={project.status === "cancelled"}>
            Add milestone
          </Button>
        }
      >
        {milestones.length === 0 ? (
          <EmptyState compact icon={Flag} title="No milestones">
            <p>Milestones mark the way: each one is reached when all of its tasks are completed.</p>
          </EmptyState>
        ) : (
          <ul className="fact-list">
            {milestones.map((m) => (
              <li key={m.milestone.id}>
                <span className="cell-stack">
                  <strong className="truncate">{m.milestone.name}</strong>
                  <small className="muted">
                    {describeCompletion(m.completion)}
                    {m.milestone.due_date ? ` · due ${formatDateTime(m.milestone.due_date)}` : ""}
                  </small>
                </span>
                <span className="link-row-end">
                  {m.overdue && <Badge tone="warn">Overdue</Badge>}
                  <Status tone={MILESTONE_STATUS[m.milestone.status].tone}>{MILESTONE_STATUS[m.milestone.status].label}</Status>
                </span>
              </li>
            ))}
          </ul>
        )}
      </Panel>

      <Panel
        title={`Tasks (${view.tasks.length})`}
        flush
        actions={
          <Button size="sm" variant="primary" icon={Plus} onClick={() => setAddingTask(true)} disabled={project.status === "cancelled" || project.status === "completed"}>
            New task
          </Button>
        }
      >
        {view.tasks.length === 0 ? (
          <EmptyState compact icon={ListChecks} title="No tasks in this project yet" />
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Task</th>
                  <th>Status</th>
                  <th>Priority</th>
                  <th>Milestone</th>
                  <th>Assigned to</th>
                  <th>Updated</th>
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
                    <td>{t.milestone ? (milestoneName.get(t.milestone) ?? "Other milestone") : <span className="muted">None</span>}</td>
                    <td>{t.assignee ? (names.get(t.assignee) ?? "Unknown") : <span className="muted">Unassigned</span>}</td>
                    <td className="faint">{formatRelative(t.updated_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      {view.dashboard.recent_changes.length > 0 && (
        <Panel title="Recent changes" flush>
          <ul className="fact-list">
            {view.dashboard.recent_changes.map((h) => (
              <li key={h.seq}>
                <span className="truncate">
                  <Link to={`/tasks/${h.task}`} className="strong-link">
                    {titles.get(h.task) ?? "Task"}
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
      )}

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
      <ConfirmDialog open={confirmCancel} onClose={() => setConfirmCancel(false)} onConfirm={() => setStatus.mutate("cancelled")} title="Cancel this project?" confirmLabel="Cancel project" danger busy={setStatus.isPending}>
        <p>
          A cancelled project cannot be reopened. Its {plural(c.remaining, "open task")} stay as they are; cancel or move them separately if they should stop.
        </p>
      </ConfirmDialog>
    </>
  );
}
