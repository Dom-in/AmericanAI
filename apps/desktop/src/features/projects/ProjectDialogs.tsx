import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { projectsApi, type Milestone, type Project } from "@/lib/api-projects";
import { queryKeys } from "@/lib/events";
import { parseObjectives } from "@/lib/projects";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { MoreOptions } from "@/features/tasks/MoreOptions";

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
      toast("success", project ? tt("projects.updated") : tt("projects.created"), saved.name);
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
      title={project ? tt("projects.editProject") : tt("projects.newProject")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="project-form" busy={save.isPending}>
            {project ? tt("common.save") : tt("projects.createProjectBtn")}
          </Button>
        </>
      }
    >
      <form id="project-form" className="form" onSubmit={submit}>
        <Field label={tt("companies.name")} error={submitted && !name.trim() ? tt("projects.nameRequired") : null}>
          {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
        </Field>
        <Field label={tt("companies.descriptionLabel")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {!project && (
          <label className="check-row">
            <input type="checkbox" checked={startActive} onChange={(e) => setStartActive(e.target.checked)} />
            <span>{tt("projects.startActive")}</span>
          </label>
        )}
        <MoreOptions startOpen={(project?.objectives.length ?? 0) > 0}>
          <Field label={tt("projects.objectives")} optional hint={tt("projects.objectivesHint")}>
            {(p) => <textarea className="textarea" rows={3} value={objectives} onChange={(e) => setObjectives(e.target.value)} {...p} />}
          </Field>
        </MoreOptions>
        {save.error && <ErrorState compact error={save.error} title={project ? tt("projects.saveFailed") : tt("projects.createFailed")} />}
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
      toast("success", tt("projects.milestoneAdded"), m.name);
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
      title={tt("projects.newMilestone")}
      description={tt("projects.milestoneDesc")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="milestone-form" busy={save.isPending}>
            {tt("projects.addMilestone")}
          </Button>
        </>
      }
    >
      <form id="milestone-form" className="form" onSubmit={submit}>
        <Field label={tt("companies.name")} error={submitted && !name.trim() ? tt("projects.milestoneNameRequired") : null}>
          {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
        </Field>
        <Field label={tt("companies.descriptionLabel")} optional>
          {(p) => <textarea className="textarea" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label={tt("projects.due")} optional>
          {(p) => <input className="input" type="date" value={due} onChange={(e) => setDue(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={tt("projects.milestoneAddFailed")} />}
      </form>
    </Dialog>
  );
}
