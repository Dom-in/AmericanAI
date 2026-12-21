/** The first task: give it, watch it, and see why it stands still or changed nothing. */
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { Button, Field, Spinner, Status } from "@/components/ui";
import { RunStatus } from "@/features/run-status/RunStatus";
import { api } from "@/lib/api";
import type { GuideRepository, GuideStep, GuideTask, PullRequestGuide } from "@/lib/api-pull-request-guide";
import { workPlaceApi } from "@/lib/api-work-place";
import { useT } from "@/lib/i18n";
import { Step } from "./Step";
import { useAct, type Act } from "./useAct";

interface Props {
  step: GuideStep;
  guide: PullRequestGuide;
  repo: GuideRepository;
  onRefresh: () => Promise<void>;
}

export function TaskStep({ step, guide, repo, onRefresh }: Props) {
  const t = useT();
  const { task } = guide;
  // One for the whole step: a task that was made but could not start shows why beside its own button.
  const act = useAct(onRefresh);
  const form = <FirstTaskForm guide={guide} repo={repo} act={act} />;
  if (!task)
    return (
      <Step why={t("prGuide.why.no_task")}>
        {form}
        {act.problem}
      </Step>
    );
  if (task.working)
    return (
      <Step why={t("prGuide.working.body")}>
        <Spinner label={t("prGuide.working.now", { name: guide.employees.find((e) => e.id === task.assignee)?.name ?? "", title: task.title })} />
        <ToTask task={task} />
      </Step>
    );
  return (
    <Step why={t(`prGuide.why.${step.problem ?? "task_held"}`, { title: task.title })}>
      {/* The run says why it stopped and has the way on: "Keep going", the approval, the limit. */}
      {task.run_id && step.problem !== "task_without_changes" && <RunStatus runId={task.run_id} />}
      {task.error && !task.run_id && <Status tone="danger">{task.error}</Status>}
      {step.problem === "task_not_started" && <Start task={task} repo={repo} act={act} />}
      {act.problem}
      <ToTask task={task} />
      {step.problem === "task_without_changes" ? form : <Disclosure inline title={t("prGuide.otherTask")}>{form}</Disclosure>}
    </Step>
  );
}

function ToTask({ task }: { task: GuideTask }) {
  const t = useT();
  return (
    <p>
      <Link to={`/tasks/${task.id}`}>{t("pullRequests.toTask")}</Link>
    </p>
  );
}

function Start({ task, repo, act }: { task: GuideTask; repo: GuideRepository; act: Act }) {
  const t = useT();
  return (
    <div className="guide-actions">
      <Button variant="primary" busy={act.busy} disabled={!task.assignee} onClick={() => act.run(() => workPlaceApi.choose(task.id, { kind: "repository", repository_id: repo.id }))}>
        {t("prGuide.do.start")}
      </Button>
    </div>
  );
}

function FirstTaskForm({ guide, repo, act }: Pick<Props, "guide" | "repo"> & { act: Act }) {
  const t = useT();
  const ready = guide.employees.filter((e) => !e.blocker);
  const [chosen, setChosen] = useState("");
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [tried, setTried] = useState(false);
  const who = ready.find((e) => e.id === chosen) ?? ready[0];

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    const company = repo.company_id;
    if (!title.trim() || !who || !company) return;
    act.run(async () => {
      // The app puts someone who works through an agent app in the repository, and hands the change in for them.
      const notes = [description.trim(), who.app ? "" : t("prGuide.task.line", { name: repo.name })].filter(Boolean).join("\n\n");
      const task = await api.taskCreate({ company, project: repo.project_id, assignee: who.id, title: title.trim(), description: notes, category: "improvement" });
      // This also starts it.
      await workPlaceApi.choose(task.id, { kind: "repository", repository_id: repo.id });
    });
  };

  return (
    <form className="guide-form" onSubmit={submit}>
      <Field label={t("prGuide.task.title")} hint={t("prGuide.task.titleHint")} error={tried && !title.trim() ? t("prGuide.task.titleMissing") : null}>
        {(p) => <input {...p} className="input" value={title} maxLength={200} onChange={(e) => setTitle(e.currentTarget.value)} />}
      </Field>
      <Field label={t("prGuide.task.details")} optional>
        {(p) => <textarea {...p} className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.currentTarget.value)} />}
      </Field>
      <Field label={t("prGuide.task.who")}>
        {(p) => (
          <select {...p} className="select" value={who?.id ?? ""} onChange={(e) => setChosen(e.currentTarget.value)}>
            {ready.map((e) => (
              <option key={e.id} value={e.id}>
                {e.title ? `${e.name}, ${e.title}` : e.name}
              </option>
            ))}
          </select>
        )}
      </Field>
      <div className="guide-actions">
        <Button variant="primary" type="submit" busy={act.busy} disabled={!who}>
          {t("prGuide.task.give")}
        </Button>
      </div>
    </form>
  );
}
