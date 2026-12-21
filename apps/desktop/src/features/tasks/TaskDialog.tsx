import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { useDeferredValue, useMemo, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, IconButton } from "@/components/ui";
import { PRIORITIES, TASK_CATEGORIES, api, type Priority, type Task, type TaskCategory } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { humanize } from "@/lib/format";
import { useOrgView, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { PRIORITY, isOpenTask } from "@/lib/work";
import { t as tt, tr } from "@/lib/i18n";
import { MoreOptions } from "./MoreOptions";
import { hasExtras } from "./task-form";

interface Props {
  companyId: string;
  /** The task being edited, or `null` to create one. */
  task: Task | null;
  onClose: () => void;
  onSaved?: (task: Task) => void;
  /** Create the task inside this project, optionally on one of its milestones. */
  project?: { id: string; name: string; milestones: readonly { id: string; name: string }[] };
}

/** `YYYY-MM-DD` in local time for a date input. */
function toDateInput(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** End of the chosen local day, so "due on the 5th" is not overdue during the 5th. */
function fromDateInput(value: string): string | null {
  if (!value) return null;
  const d = new Date(`${value}T23:59:59`);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

export function TaskDialog({ companyId, task, onClose, onSaved, project }: Props) {
  const client = useQueryClient();
  const org = useOrgView(companyId, false);
  const others = useTasks({ company: companyId }, task === null);
  const [title, setTitle] = useState(task?.title ?? "");
  const [description, setDescription] = useState(task?.description ?? "");
  const [priority, setPriority] = useState<Priority>(task?.priority ?? "normal");
  const [assignee, setAssignee] = useState(task?.assignee ?? "");
  const [deadline, setDeadline] = useState(toDateInput(task?.deadline ?? null));
  const [criteria, setCriteria] = useState<string[]>(task?.spec.acceptance_criteria.length ? task.spec.acceptance_criteria : [""]);
  const [skills, setSkills] = useState((task?.spec.required_skills ?? []).join(", "));
  const [dependencies, setDependencies] = useState<ReadonlySet<string>>(new Set());
  const [milestone, setMilestone] = useState("");
  const [submitted, setSubmitted] = useState(false);

  // A new task's kind is suggested until the owner chooses one; an existing task keeps its own.
  const [chosen, setChosen] = useState<TaskCategory | null>(task?.category ?? null);
  const person = org.data?.employees.find((r) => r.employee.id === assignee)?.employee ?? null;
  const words = useDeferredValue(title.trim());
  const job = person?.title ?? null;
  const suggestion = useQuery({ queryKey: queryKeys.taskKind(words, job), queryFn: () => api.taskKindSuggest(words, job), enabled: chosen === null && (words !== "" || job !== null), staleTime: Infinity, placeholderData: (before) => before }).data;
  const category = chosen ?? suggestion?.category ?? "other";
  const suggestedHint = chosen !== null || !suggestion ? tt("tasks.kindHint") : suggestion.from === "title" ? tt("tasks.kindFromTitle") : tt("tasks.kindFromJob", { name: person?.name ?? "" });

  const candidates = useMemo(() => (others.data ?? []).filter((t) => isOpenTask(t.status)), [others.data]);
  const cleanCriteria = criteria.map((c) => c.trim()).filter(Boolean);
  const cleanSkills = skills
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);

  const save = useMutation({
    mutationFn: async (start: boolean): Promise<{ saved: Task; startError: Error | null }> => {
      if (task) {
        const saved = await api.taskUpdate(task.id, {
          title: title.trim(),
          description: description.trim(),
          priority,
          category,
          deadline: fromDateInput(deadline),
          spec: { ...task.spec, acceptance_criteria: cleanCriteria, required_skills: cleanSkills },
        });
        return { saved, startError: null };
      }
      const saved = await api.taskCreate({
        company: companyId,
        title: title.trim(),
        description: description.trim(),
        priority,
        category,
        assignee: assignee || null,
        deadline: fromDateInput(deadline),
        dependencies: [...dependencies],
        spec: { acceptance_criteria: cleanCriteria, required_skills: cleanSkills },
        project: project?.id ?? null,
        milestone: milestone || null,
      });
      if (!start || !assignee) return { saved, startError: null };
      // The task exists from here on: a refused start must not read as "not created".
      const startError = await api.workAssignAndStart(saved.id, assignee).then(
        () => null,
        (e: unknown) => (e instanceof Error ? e : new Error(String(e))),
      );
      return { saved, startError };
    },
    onSuccess: ({ saved, startError }, start) => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      if (startError) toast("error", tt("tasks.createdNotStarted"), startError.message);
      else toast("success", task ? tt("tasks.updated") : start ? tt("tasks.createdStarted") : tt("tasks.created"), saved.title);
      onSaved?.(saved);
      onClose();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (!title.trim()) return;
    // Enter uses the first submit button, which never starts paid work by itself.
    const submitter = (e.nativeEvent as SubmitEvent).submitter;
    save.mutate(canStart && submitter instanceof HTMLButtonElement && submitter.value === "start");
  };
  // A task that waits for others cannot start yet, so only saving it is offered.
  const canStart = !task && assignee !== "" && dependencies.size === 0;
  const setCriterion = (i: number, value: string) => setCriteria((list) => list.map((c, j) => (j === i ? value : c)));

  return (
    <Dialog
      open
      onClose={onClose}
      title={task ? tt("tasks.editTask") : tt("tasks.newTask")}
      description={!task && project ? tt("tasks.inProject", { name: project.name }) : undefined}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant={canStart ? "secondary" : "primary"} type="submit" value="save" form="task-form" busy={save.isPending && !save.variables} disabled={save.isPending}>
            {task ? tt("common.save") : canStart ? tt("tasks.createOnly") : tt("tasks.createTask")}
          </Button>
          {canStart && (
            <Button variant="primary" type="submit" value="start" form="task-form" busy={save.isPending && save.variables} disabled={save.isPending}>
              {tt("tasks.createAndStart")}
            </Button>
          )}
        </>
      }
    >
      <form id="task-form" className="form" onSubmit={submit}>
        <Field label={tt("tasks.fieldTitle")} error={submitted && !title.trim() ? tt("tasks.titleRequired") : null}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} placeholder={tt("tasks.titlePlaceholder")} autoFocus {...p} />}
        </Field>
        <Field label={tt("tasks.fieldDescription")} optional hint={tt("tasks.descriptionHint")}>
          {(p) => <textarea className="textarea" rows={4} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {!task && (
          <Field label={tt("tasks.assignTo")} optional hint={tt("tasks.assignToHint")}>
            {(p) => (
              <select className="select" value={assignee} onChange={(e) => setAssignee(e.target.value)} {...p}>
                <option value="">{tt("tasks.nobodyYet")}</option>
                {(org.data?.employees ?? [])
                  .filter((r) => r.employee.status !== "retired")
                  .map((r) => (
                    <option key={r.employee.id} value={r.employee.id}>
                      {r.employee.name} ({r.employee.title})
                    </option>
                  ))}
              </select>
            )}
          </Field>
        )}

        <Field label={tt("tasks.kindOfWork")} hint={suggestedHint}>
          {(p) => (
            <select className="select" value={category} onChange={(e) => setChosen(e.target.value as TaskCategory)} {...p}>
              {TASK_CATEGORIES.map((v) => (
                <option key={v} value={v}>
                  {tr(`tasks.category.${v}`, humanize(v))}
                </option>
              ))}
            </select>
          )}
        </Field>

        <MoreOptions startOpen={task !== null && hasExtras(task)}>
          <div className="form-row">
            <Field label={tt("tasks.col.priority.label")}>
              {(p) => (
                <select className="select" value={priority} onChange={(e) => setPriority(e.target.value as Priority)} {...p}>
                  {PRIORITIES.map((v) => (
                    <option key={v} value={v}>
                      {PRIORITY[v].label}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label={tt("tasks.col.deadline.label")} optional>
              {(p) => <input className="input" type="date" value={deadline} onChange={(e) => setDeadline(e.target.value)} {...p} />}
            </Field>
          </div>
          {!task && project && project.milestones.length > 0 && (
            <Field label={tt("tasks.milestone")} optional hint={tt("tasks.milestoneHint")}>
              {(p) => (
                <select className="select" value={milestone} onChange={(e) => setMilestone(e.target.value)} {...p}>
                  <option value="">{tt("tasks.none")}</option>
                  {project.milestones.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          )}

          <fieldset className="fieldset">
            <legend>{tt("tasks.criteria")}</legend>
            <p className="field-hint">{tt("tasks.criteriaHint")}</p>
            <ul className="criteria-edit">
              {criteria.map((c, i) => (
                <li key={i}>
                  <span className="faint num">{i + 1}</span>
                  <input className="input" aria-label={tt("tasks.criterionN", { n: i + 1 })} value={c} onChange={(e) => setCriterion(i, e.target.value)} placeholder={tt("tasks.criterionPlaceholder")} />
                  <IconButton icon={X} label={tt("tasks.removeCriterion", { n: i + 1 })} onClick={() => setCriteria((list) => (list.length === 1 ? [""] : list.filter((_, j) => j !== i)))} />
                </li>
              ))}
            </ul>
            <Button size="sm" icon={Plus} onClick={() => setCriteria((list) => [...list, ""])}>
              {tt("tasks.addCriterion")}
            </Button>
          </fieldset>

          <Field label={tt("tasks.skillsNeeded")} optional hint={tt("tasks.skillsHint")}>
            {(p) => <input className="input" value={skills} onChange={(e) => setSkills(e.target.value)} {...p} />}
          </Field>

          {!task && candidates.length > 0 && (
            <fieldset className="fieldset">
              <legend>{tt("tasks.dependsOn")}</legend>
              <p className="field-hint">{tt("tasks.dependsOnHint")}</p>
              <ul className="check-list">
                {candidates.map((t) => (
                  <li key={t.id}>
                    <label>
                      <input
                        type="checkbox"
                        checked={dependencies.has(t.id)}
                        onChange={(e) =>
                          setDependencies((s) => {
                            const next = new Set(s);
                            if (e.target.checked) next.add(t.id);
                            else next.delete(t.id);
                            return next;
                          })
                        }
                      />
                      <span className="truncate">{t.title}</span>
                    </label>
                  </li>
                ))}
              </ul>
            </fieldset>
          )}
        </MoreOptions>
        {save.error && <ErrorState compact error={save.error} title={task ? tt("tasks.saveFailed") : tt("tasks.createFailed")} />}
      </form>
    </Dialog>
  );
}
