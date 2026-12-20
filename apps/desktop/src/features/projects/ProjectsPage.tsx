import { FolderKanban, Plus } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Page, Skeleton, Status } from "@/components/ui";
import { useCurrentCompany } from "@/lib/company";
import { formatRelative } from "@/lib/format";
import { PROJECT_STATUS, describeCompletion } from "@/lib/projects";
import { useProjects } from "@/lib/queries";
import { ProjectDialog } from "./ProjectDialogs";
import { t as tt } from "@/lib/i18n";

export function ProjectsPage() {
  const [creating, setCreating] = useState(false);
  // The empty state holds the one button until there is a project.
  const started = (useProjects(useCurrentCompany().company?.id ?? null).data ?? []).length > 0;
  return (
    <Page
      wide
      title={tt("projects.title")}
      description={tt("projects.description")}
      actions={
        <>
          <CompanyPicker />
          {started && (
            <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
              {tt("projects.newProject")}
            </Button>
          )}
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
      {projects.error && <ErrorState error={projects.error} title={tt("projects.listFailed")} onRetry={() => void projects.refetch()} />}
      <section className="task-list" aria-label={tt("projects.title")}>
        <div>
          {projects.isPending ? (
            <Skeleton lines={4} />
          ) : projects.error ? null : rows.length === 0 ? (
            <EmptyState
              icon={FolderKanban}
              title={tt("projects.noneYet")}
              actions={
                <Button variant="primary" icon={Plus} onClick={() => onCreatingChange(true)}>
                  {tt("projects.createProject")}
                </Button>
              }
            >
              <p>{tt("projects.noneYetBody")}</p>
            </EmptyState>
          ) : (
            <div className="table-wrap">
              <table aria-label={tt("projects.title")} className="table">
                <thead>
                  <tr>
                    <th scope="col">{tt("projects.project")}</th>
                    <th scope="col">{tt("projects.col.status")}</th>
                    <th scope="col">{tt("projects.progress")}</th>
                    <th scope="col">{tt("projects.col.openWork")}</th>
                    <th scope="col">{tt("projects.col.risks")}</th>
                    <th scope="col">{tt("projects.col.updated")}</th>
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
                      <td>{progress.counts.total === 0 ? <span className="muted">{tt("projects.noTasks")}</span> : tt("projects.nTasks", { count: progress.counts.remaining })}</td>
                      <td>{progress.risks.length === 0 ? <span className="muted">{tt("tasks.none")}</span> : <Badge tone="warn">{tt("projects.nRisks", { count: progress.risks.length })}</Badge>}</td>
                      <td className="faint">{formatRelative(project.updated_at)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>
      {creating && <ProjectDialog companyId={companyId} project={null} onClose={() => onCreatingChange(false)} onSaved={(p) => navigate(`/projects/${p.id}`)} />}
    </>
  );
}
