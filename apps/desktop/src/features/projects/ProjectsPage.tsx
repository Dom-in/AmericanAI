import { FolderKanban, Plus } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Page, Skeleton, Status } from "@/components/ui";
import { formatRelative, plural } from "@/lib/format";
import { PROJECT_STATUS, describeCompletion } from "@/lib/projects";
import { useProjects } from "@/lib/queries";
import { ProjectDialog } from "./ProjectDialogs";

export function ProjectsPage() {
  const [creating, setCreating] = useState(false);
  return (
    <Page
      wide
      title="Projects"
      description="Bodies of work with objectives, milestones and tasks. Progress is counted from the tasks themselves."
      actions={
        <>
          <CompanyPicker />
          <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
            New project
          </Button>
        </>
      }
    >
      <CompanyGate>{(companyId) => <ProjectsBody companyId={companyId} creating={creating} onCreatingChange={setCreating} />}</CompanyGate>
    </Page>
  );
}

function ProjectsBody({ companyId, creating, onCreatingChange }: { companyId: string; creating: boolean; onCreatingChange: (open: boolean) => void }) {
  const navigate = useNavigate();
  const projects = useProjects(companyId);
  const rows = projects.data ?? [];
  return (
    <>
      {projects.error && <ErrorState error={projects.error} title="Projects could not be loaded" onRetry={() => void projects.refetch()} />}
      <section className="panel">
        <div className="panel-body panel-body-flush">
          {projects.isPending ? (
            <Skeleton lines={4} />
          ) : rows.length === 0 ? (
            <EmptyState
              icon={FolderKanban}
              title="No projects yet"
              actions={
                <Button variant="primary" icon={Plus} onClick={() => onCreatingChange(true)}>
                  Create a project
                </Button>
              }
            >
              <p>A project groups tasks under stated objectives, with milestones to mark the way. You can also have the CEO draft one from an objective in Planning.</p>
            </EmptyState>
          ) : (
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Project</th>
                    <th>Status</th>
                    <th>Progress</th>
                    <th>Open work</th>
                    <th>Risks</th>
                    <th>Updated</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map(({ project, progress }) => (
                    <tr key={project.id} className="is-clickable" onClick={() => navigate(`/projects/${project.id}`)}>
                      <td>
                        <div className="cell-stack">
                          <Link to={`/projects/${project.id}`} className="strong-link truncate" onClick={(e) => e.stopPropagation()}>
                            {project.name}
                          </Link>
                          {project.description && <small className="truncate">{project.description}</small>}
                        </div>
                      </td>
                      <td>
                        <Status tone={PROJECT_STATUS[project.status].tone}>{PROJECT_STATUS[project.status].label}</Status>
                      </td>
                      <td>{describeCompletion(progress.completion)}</td>
                      <td>{progress.counts.total === 0 ? <span className="muted">No tasks</span> : plural(progress.counts.remaining, "task")}</td>
                      <td>{progress.risks.length === 0 ? <span className="muted">None</span> : <Badge tone="warn">{plural(progress.risks.length, "risk")}</Badge>}</td>
                      <td className="faint">{formatRelative(project.updated_at)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
        {rows.length > 0 && <footer className="table-foot">{plural(rows.length, "project")}</footer>}
      </section>
      {creating && <ProjectDialog companyId={companyId} project={null} onClose={() => onCreatingChange(false)} onSaved={(p) => navigate(`/projects/${p.id}`)} />}
    </>
  );
}
