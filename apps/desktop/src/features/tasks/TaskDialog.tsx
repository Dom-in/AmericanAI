import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, IconButton } from "@/components/ui";
import { PRIORITIES, TASK_CATEGORIES, api, type Priority, type Task, type TaskCategory } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { humanize } from "@/lib/format";
import { useOrgView, useTasks } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { PRIORITY, isOpenTask } from "@/lib/work";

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
  const [category, setCategory] = useState<TaskCategory>(task?.category ?? "other");
  const [assignee, setAssignee] = useState(task?.assignee ?? "");
  const [deadline, setDeadline] = useState(toDateInput(task?.deadline ?? null));
  const [criteria, setCriteria] = useState<string[]>(task?.spec.acceptance_criteria.length ? task.spec.acceptance_criteria : [""]);
  const [skills, setSkills] = useState((task?.spec.required_skills ?? []).join(", "));
  const [dependencies, setDependencies] = useState<ReadonlySet<string>>(new Set());
  const [milestone, setMilestone] = useState("");
  const [submitted, setSubmitted] = useState(false);

  const candidates = useMemo(() => (others.data ?? []).filter((t) => isOpenTask(t.status)), [others.data]);
  const cleanCriteria = criteria.map((c) => c.trim()).filter(Boolean);
  const cleanSkills = skills
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);

  const save = useMutation({
    mutationFn: async (): Promise<Task> => {
      if (task) {
        return api.taskUpdate(task.id, {
          title: title.trim(),
          description: description.trim(),
          priority,
          category,
          deadline: fromDateInput(deadline),
          spec: { ...task.spec, acceptance_criteria: cleanCriteria, required_skills: cleanSkills },
        });
      }
      return api.taskCreate({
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
    },
    onSuccess: (saved) => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      toast("success", task ? "Task updated" : "Task created", saved.title);
      onSaved?.(saved);
      onClose();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (!title.trim()) return;
    save.mutate();
  };
  const setCriterion = (i: number, value: string) => setCriteria((list) => list.map((c, j) => (j === i ? value : c)));

  return (
    <Dialog
      open
      onClose={onClose}
      title={task ? "Edit task" : "New task"}
      description={!task && project ? `In project ${project.name}` : undefined}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="task-form" busy={save.isPending}>
            {task ? "Save" : "Create task"}
          </Button>
        </>
      }
    >
      <form id="task-form" className="form" onSubmit={submit}>
        <Field label="Title" error={submitted && !title.trim() ? "Say what needs doing." : null}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} autoFocus {...p} />}
        </Field>
        <Field label="Description" optional hint="Everything the employee needs to know. This is what they are given.">
          {(p) => <textarea className="textarea" rows={4} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <div className="form-row form-row-3">
          <Field label="Priority">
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
          <Field label="Kind of work">
            {(p) => (
              <select className="select" value={category} onChange={(e) => setCategory(e.target.value as TaskCategory)} {...p}>
                {TASK_CATEGORIES.map((v) => (
                  <option key={v} value={v}>
                    {humanize(v)}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="Due" optional>
            {(p) => <input className="input" type="date" value={deadline} onChange={(e) => setDeadline(e.target.value)} {...p} />}
          </Field>
        </div>
        {!task && (
          <Field label="Assign to" optional hint="You can also assign later, or take a suggestion from the task list.">
            {(p) => (
              <select className="select" value={assignee} onChange={(e) => setAssignee(e.target.value)} {...p}>
                <option value="">Nobody yet</option>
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

        {!task && project && project.milestones.length > 0 && (
          <Field label="Milestone" optional hint="The milestone this task counts towards.">
            {(p) => (
              <select className="select" value={milestone} onChange={(e) => setMilestone(e.target.value)} {...p}>
                <option value="">None</option>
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
          <legend>Acceptance criteria</legend>
          <p className="field-hint">What must be true for the task to count as done. Each one needs passing evidence, or your sign-off in review, before the task can be completed.</p>
          <ul className="criteria-edit">
            {criteria.map((c, i) => (
              <li key={i}>
                <span className="faint num">{i + 1}</span>
                <input className="input" aria-label={`Criterion ${i + 1}`} value={c} onChange={(e) => setCriterion(i, e.target.value)} placeholder="For example: the report lists three competitors" />
                <IconButton icon={X} label={`Remove criterion ${i + 1}`} onClick={() => setCriteria((list) => (list.length === 1 ? [""] : list.filter((_, j) => j !== i)))} />
              </li>
            ))}
          </ul>
          <Button size="sm" icon={Plus} onClick={() => setCriteria((list) => [...list, ""])}>
            Add criterion
          </Button>
        </fieldset>

        <Field label="Skills needed" optional hint="Separated by commas. Used to suggest who should take the task.">
          {(p) => <input className="input" value={skills} onChange={(e) => setSkills(e.target.value)} {...p} />}
        </Field>

        {!task && candidates.length > 0 && (
          <fieldset className="fieldset">
            <legend>Depends on</legend>
            <p className="field-hint">This task waits until the ones you tick are completed.</p>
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
        {save.error && <ErrorState compact error={save.error} title={task ? "The task could not be saved" : "The task could not be created"} />}
      </form>
    </Dialog>
  );
}
