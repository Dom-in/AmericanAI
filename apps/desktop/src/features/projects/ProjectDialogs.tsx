import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { projectsApi, type Milestone, type Project } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { parseObjectives } from "@/lib/projects";
import { toast } from "@/lib/toast";

/** Create a project, or edit the name, description and objectives of one. */
export function ProjectDialog({ companyId, project, onClose, onSaved }: { companyId: string; project: Project | null; onClose: () => void; onSaved?: (p: Project) => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(project?.name ?? "");
  const [description, setDescription] = useState(project?.description ?? "");
  const [objectives, setObjectives] = useState((project?.objectives ?? []).join("\n"));
  const [startActive, setStartActive] = useState(false);
  const [submitted, setSubmitted] = useState(false);

  const save = useMutation({
    mutationFn: () => {
      const fields = { name: name.trim(), description: description.trim(), objectives: parseObjectives(objectives) };
      return project ? projectsApi.projectUpdate(project.id, fields) : projectsApi.projectCreate({ company: companyId, ...fields, status: startActive ? "active" : "planning" });
    },
    onSuccess: (saved) => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      toast("success", project ? "Project updated" : "Project created", saved.name);
      onSaved?.(saved);
      onClose();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (name.trim()) save.mutate();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={project ? "Edit project" : "New project"}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="project-form" busy={save.isPending}>
            {project ? "Save" : "Create project"}
          </Button>
        </>
      }
    >
      <form id="project-form" className="form" onSubmit={submit}>
        <Field label="Name" error={submitted && !name.trim() ? "Give the project a name." : null}>
          {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
        </Field>
        <Field label="Description" optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label="Objectives" optional hint="One per line: what the project is for.">
          {(p) => <textarea className="textarea" rows={3} value={objectives} onChange={(e) => setObjectives(e.target.value)} {...p} />}
        </Field>
        {!project && (
          <label className="check-row">
            <input type="checkbox" checked={startActive} onChange={(e) => setStartActive(e.target.checked)} />
            <span>Start it as active (otherwise it starts in planning, and its tasks are not handed out yet)</span>
          </label>
        )}
        {save.error && <ErrorState compact error={save.error} title={project ? "The project could not be saved" : "The project could not be created"} />}
      </form>
    </Dialog>
  );
}

/** `YYYY-MM-DD` (local) to the end of that day, so "due on the 5th" is not overdue during the 5th. */
function endOfDay(value: string): string | null {
  if (!value) return null;
  const d = new Date(`${value}T23:59:59`);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

export function MilestoneDialog({ projectId, onClose }: { projectId: string; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [due, setDue] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const save = useMutation({
    mutationFn: (): Promise<Milestone> => projectsApi.projectMilestoneCreate(projectId, { name: name.trim(), description: description.trim(), due_date: endOfDay(due) }),
    onSuccess: (m) => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      toast("success", "Milestone added", m.name);
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (name.trim()) save.mutate();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title="New milestone"
      description="A milestone is reached when every task attached to it is completed."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="milestone-form" busy={save.isPending}>
            Add milestone
          </Button>
        </>
      }
    >
      <form id="milestone-form" className="form" onSubmit={submit}>
        <Field label="Name" error={submitted && !name.trim() ? "Give the milestone a name." : null}>
          {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
        </Field>
        <Field label="Description" optional>
          {(p) => <textarea className="textarea" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label="Due" optional>
          {(p) => <input className="input" type="date" value={due} onChange={(e) => setDue(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title="The milestone could not be added" />}
      </form>
    </Dialog>
  );
}
