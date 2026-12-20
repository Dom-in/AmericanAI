import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link2, Pencil, Plus, Target, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { Badge, Button, EmptyState, ErrorState, IconButton, Panel, Skeleton } from "@/components/ui";
import type { Company, Task } from "@/lib/api";
import { goalsApi, type CompanyGoals, type Goal, type GoalTarget } from "@/lib/api-goals";
import type { ProjectRow } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { goalRows, isClosed, type GoalRow } from "@/lib/goals";
import { t } from "@/lib/i18n";
import { useProjects, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { GoalDialog, LinkDialog } from "./GoalDialogs";
import { useCompanyGoals } from "./useGoals";
import "./goals.css";

/**
 * A company's lasting goals, with the projects and tasks working towards
 * each. Employees are told the goal of the task they are on. A goal starts
 * no work and gives no permission.
 */
export function GoalsPanel({ company }: { company: Company }) {
  const goals = useCompanyGoals(company.id);
  // `null`: a new goal.
  const [editing, setEditing] = useState<Goal | null | undefined>(undefined);
  const data = goals.data;

  return (
    <Panel
      title={t("goals.title")}
      actions={
        data && data.goals.length > 0 ? (
          <Button size="sm" icon={Plus} onClick={() => setEditing(null)}>
            {t("goals.add")}
          </Button>
        ) : undefined
      }
    >
      {goals.error && <ErrorState compact error={goals.error} title={t("goals.loadFailed")} onRetry={() => void goals.refetch()} />}
      {goals.isPending && <Skeleton lines={3} />}
      {data && data.goals.length === 0 && (
        <EmptyState
          compact
          icon={Target}
          title={t("goals.emptyTitle")}
          actions={
            <Button variant="primary" icon={Plus} onClick={() => setEditing(null)}>
              {t("goals.add")}
            </Button>
          }
        >
          <p>{t("goals.emptyBody")}</p>
        </EmptyState>
      )}
      {data && data.goals.length > 0 && <GoalList goals={data} onEdit={setEditing} />}
      {data && editing !== undefined && <GoalDialog goals={data} goal={editing} onClose={() => setEditing(undefined)} />}
    </Panel>
  );
}

function GoalList({ goals, onEdit }: { goals: CompanyGoals; onEdit: (goal: Goal) => void }) {
  const projects = useProjects(goals.company_id);
  const tasks = useTasks({ company: goals.company_id });
  const [linking, setLinking] = useState<Goal | null>(null);
  const rows = useMemo(() => goalRows(goals), [goals]);
  const open = rows.filter((r) => !isClosed(r.goal));
  const closed = rows.filter((r) => isClosed(r.goal));
  const workError = projects.error ?? tasks.error;
  const item = (row: GoalRow) => <GoalItem key={row.goal.id} row={row} projects={projects.data ?? []} tasks={tasks.data ?? []} onEdit={onEdit} onLink={setLinking} />;

  return (
    <>
      {workError && <ErrorState compact error={workError} title={t("goals.workFailed")} />}
      {open.length > 0 && <ul className="goal-list">{open.map(item)}</ul>}
      {closed.length > 0 && (
        <details className="goal-closed">
          <summary>{t("goals.closed", { count: closed.length })}</summary>
          <ul className="goal-list">{closed.map(item)}</ul>
        </details>
      )}
      {linking && <LinkDialog goals={goals} goal={linking} projects={projects.data ?? []} tasks={tasks.data ?? []} onClose={() => setLinking(null)} />}
    </>
  );
}

function GoalItem({ row, projects, tasks, onEdit, onLink }: { row: GoalRow; projects: ProjectRow[]; tasks: Task[]; onEdit: (goal: Goal) => void; onLink: (goal: Goal) => void }) {
  const { goal } = row;
  const client = useQueryClient();
  const unlink = useMutation({
    mutationFn: (target: GoalTarget) => goalsApi.link(goal.company_id, target, null),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.companyGoals(goal.company_id) }),
    onError: (e) => toast("error", t("goals.unlinkFailed"), e.message),
  });
  const links: { target: GoalTarget; name: string; to: string }[] = [
    ...row.projectIds.map((id) => ({ target: { kind: "project" as const, id }, name: projects.find((p) => p.project.id === id)?.project.name ?? t("goals.aProject"), to: `/projects/${id}` })),
    ...row.taskIds.map((id) => ({ target: { kind: "task" as const, id }, name: tasks.find((x) => x.id === id)?.title ?? t("goals.aTask"), to: `/tasks/${id}` })),
  ];

  return (
    <li>
      <div className="goal-head">
        <div>
          <strong className="selectable">{goal.title}</strong> {goal.status !== "active" && <Badge tone={goal.status === "reached" ? "ok" : "neutral"}>{t(`goals.status.${goal.status}`)}</Badge>}
          {goal.why && <p className="goal-why selectable">{goal.why}</p>}
        </div>
        <span className="row-actions">
          {!isClosed(goal) && (
            <Button size="sm" icon={Link2} onClick={() => onLink(goal)}>
              {t("goals.linkWork")}
            </Button>
          )}
          <IconButton icon={Pencil} label={t("goals.editNamed", { goal: goal.title })} onClick={() => onEdit(goal)} />
        </span>
      </div>
      <p className="goal-progress muted">{row.total > 0 ? t("goals.progress", { count: row.total, done: row.done }) : t("goals.noTasks")}</p>
      {links.length > 0 && (
        <ul className="goal-links">
          {links.map((l) => (
            <li key={`${l.target.kind}-${l.target.id}`}>
              <Link to={l.to} className="strong-link truncate">
                {l.name}
              </Link>
              <IconButton icon={X} size={12} label={t("goals.unlink", { name: l.name })} disabled={unlink.isPending} onClick={() => unlink.mutate(l.target)} />
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}
