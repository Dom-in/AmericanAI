import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import type { Task } from "@/lib/api";
import { GOAL_STATUSES, goalsApi, type CompanyGoals, type Goal, type GoalStatus, type GoalTarget } from "@/lib/api-goals";
import type { ProjectRow } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { isOpenTask } from "@/lib/work";

/** Add a goal (`goal` is null) or change one. */
export function GoalDialog({ goals, goal, onClose }: { goals: CompanyGoals; goal: Goal | null; onClose: () => void }) {
  const client = useQueryClient();
  const [title, setTitle] = useState(goal?.title ?? "");
  const [why, setWhy] = useState(goal?.why ?? "");
  const [status, setStatus] = useState<GoalStatus>(goal?.status ?? "active");
  const [submitted, setSubmitted] = useState(false);
  const titleTooLong = [...title.trim()].length > goals.title_max_chars;
  const whyTooLong = [...why.trim()].length > goals.why_max_chars;

  const save = useMutation({
    mutationFn: () => goalsApi.save(goals.company_id, goal?.id ?? null, { title: title.trim(), why: why.trim(), status }),
    onSuccess: (saved) => {
      void client.invalidateQueries({ queryKey: queryKeys.companyGoals(goals.company_id) });
      toast("success", t("goals.saved"), saved.title);
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (title.trim() && !titleTooLong && !whyTooLong) save.mutate();
  };
  const titleError = titleTooLong ? t("goals.tooLong", { max: goals.title_max_chars }) : submitted && !title.trim() ? t("goals.titleRequired") : undefined;

  return (
    <Dialog
      open
      onClose={onClose}
      title={goal ? t("goals.edit") : t("goals.add")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="goal-form" busy={save.isPending}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form id="goal-form" className="form" onSubmit={submit}>
        <Field label={t("goals.titleLabel")} error={titleError}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} placeholder={t("goals.titlePlaceholder")} data-autofocus {...p} />}
        </Field>
        <Field label={t("goals.whyLabel")} optional hint={t("goals.whyHint")} error={whyTooLong ? t("goals.tooLong", { max: goals.why_max_chars }) : undefined}>
          {(p) => <textarea className="textarea" rows={3} value={why} onChange={(e) => setWhy(e.target.value)} {...p} />}
        </Field>
        {goal && (
          <Field label={t("goals.statusLabel")} hint={t(`goals.statusHint.${status}`)}>
            {(p) => (
              <select className="select" value={status} onChange={(e) => setStatus(e.target.value as GoalStatus)} {...p}>
                {GOAL_STATUSES.map((s) => (
                  <option key={s} value={s}>
                    {t(`goals.status.${s}`)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {save.error && <ErrorState compact error={save.error} title={t("goals.saveFailed")} />}
      </form>
    </Dialog>
  );
}

/** Link an unfinished project or task to `goal`. One already linked elsewhere moves here, and the list says so. */
export function LinkDialog({ goals, goal, projects, tasks, onClose }: { goals: CompanyGoals; goal: Goal; projects: ProjectRow[]; tasks: Task[]; onClose: () => void }) {
  const client = useQueryClient();
  const [choice, setChoice] = useState("");
  const goalTitle = (id: string | undefined) => goals.goals.find((g) => g.id === id)?.title;
  const projectGoal = (id: string) => goals.projects.find((p) => p.project_id === id)?.goal_id;
  const taskGoal = (id: string) => goals.tasks.find((x) => x.task_id === id && x.via === "task")?.goal_id;
  const label = (name: string, current: string | undefined) => (current ? t("goals.movesFrom", { name, goal: goalTitle(current) ?? "" }) : name);
  const openProjects = projects.map((p) => p.project).filter((p) => p.status !== "completed" && p.status !== "cancelled" && projectGoal(p.id) !== goal.id);
  const openTasks = tasks.filter((x) => isOpenTask(x.status) && taskGoal(x.id) !== goal.id);
  const nothing = openProjects.length + openTasks.length === 0;

  const link = useMutation({
    mutationFn: () => {
      const [kind, id] = choice.split(":") as [GoalTarget["kind"], string];
      return goalsApi.link(goals.company_id, { kind, id }, goal.id);
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.companyGoals(goals.company_id) });
      onClose();
    },
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("goals.linkWork")}
      description={goal.title}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="goal-link-form" busy={link.isPending} why={!choice && t("whyOff.choose")}>
            {t("goals.link")}
          </Button>
        </>
      }
    >
      <form
        id="goal-link-form"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (choice) link.mutate();
        }}
      >
        {nothing ? (
          <p>{t("goals.nothingToLink")}</p>
        ) : (
          <Field label={t("goals.linkLabel")} hint={t("goals.linkHint")}>
            {(p) => (
              <select className="select" value={choice} onChange={(e) => setChoice(e.target.value)} {...p}>
                <option value="">{t("goals.choose")}</option>
                {openProjects.length > 0 && (
                  <optgroup label={t("goals.projects")}>
                    {openProjects.map((x) => (
                      <option key={x.id} value={`project:${x.id}`}>
                        {label(x.name, projectGoal(x.id))}
                      </option>
                    ))}
                  </optgroup>
                )}
                {openTasks.length > 0 && (
                  <optgroup label={t("goals.tasks")}>
                    {openTasks.map((x) => (
                      <option key={x.id} value={`task:${x.id}`}>
                        {label(x.title, taskGoal(x.id))}
                      </option>
                    ))}
                  </optgroup>
                )}
              </select>
            )}
          </Field>
        )}
        {link.error && <ErrorState compact error={link.error} title={t("goals.linkFailed")} />}
      </form>
    </Dialog>
  );
}
