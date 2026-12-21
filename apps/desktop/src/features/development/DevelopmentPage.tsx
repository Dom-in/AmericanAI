/**
 * Development: every task's own copy of a repository, and what is going on in it. The list is
 * what the app really made on this computer; opening one shows its changes and actions.
 */
import { useQuery } from "@tanstack/react-query";
import { Code2, GitBranch } from "lucide-react";
import { Link } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { List, ListRow } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, EmptyState, Page, Skeleton, Status } from "@/components/ui";
import { Avatar, CompanyGate, CompanyPicker } from "@/components/work";
import { devWorkspacesApi, type DevWorkspace } from "@/lib/api-dev-workspaces";
import { taskTitle } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { plural, useT } from "@/lib/i18n";
import { inOrder, refreshEvery } from "./logic";
import "./development.css";

export function DevelopmentPage() {
  const t = useT();
  return (
    <Page title={t("nav.area.development.label")} description={t("nav.area.development.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <Workspaces key={companyId} companyId={companyId} />}</CompanyGate>
      <HowKeptApart />
    </Page>
  );
}

function Workspaces({ companyId }: { companyId: string }) {
  const t = useT();
  const list = useQuery({
    queryKey: queryKeys.devWorkspaces(companyId),
    queryFn: () => devWorkspacesApi.list(companyId),
    refetchInterval: (q) => refreshEvery(q.state.data),
  });
  if (list.isPending)
    return (
      <div className="panel">
        <Skeleton lines={5} />
      </div>
    );
  if (list.error) return <LoadProblem error={list.error} title={t("development.loadFailed")} onRetry={() => void list.refetch()} />;
  if (list.data.length === 0)
    return (
      <div className="panel">
        <EmptyState
          icon={Code2}
          title={t("development.empty")}
          actions={
            <Link to="/repositories" className="btn btn-primary">
              <GitBranch size={14} aria-hidden />
              <span>{t("development.goToRepositories")}</span>
            </Link>
          }
        >
          <p>{t("development.emptyBody")}</p>
        </EmptyState>
      </div>
    );
  return (
    <section className="panel">
      <div className="panel-body panel-body-flush">
        <List label={t("nav.area.development.label")}>
          {inOrder(list.data).map((w) => (
            <WorkspaceRow key={w.id} workspace={w} />
          ))}
        </List>
      </div>
    </section>
  );
}

function WorkspaceRow({ workspace: w }: { workspace: DevWorkspace }) {
  const who = w.employee_name;
  return (
    <ListRow
      to={`/development/${w.id}`}
      leading={who ? <Avatar id={w.employee_id ?? undefined} name={who} size="sm" /> : <Code2 size={16} aria-hidden />}
      title={taskTitle(w.task_title) ?? w.branch}
      meta={[who, w.project, w.repository, w.branch].filter(Boolean).join(" · ")}
      dim={w.missing}
      trailing={
        <>
          {w.approvals_waiting > 0 && <Badge tone="warn">{plural("development.waiting", w.approvals_waiting)}</Badge>}
          <WorkspaceState workspace={w} />
          {w.changed_files !== null && <span className="muted">{plural("development.changedFiles", w.changed_files)}</span>}
        </>
      }
    />
  );
}

/** What is going on in it, in a few words; nothing when nothing is. */
export function WorkspaceState({ workspace: w }: { workspace: DevWorkspace }) {
  const t = useT();
  if (w.missing) return <Status tone="warn">{t("development.folderGone")}</Status>;
  if (w.problem) return <Status tone="danger">{t("development.unreadable")}</Status>;
  return (
    <>
      {w.working && <Status tone="accent">{t("development.working")}</Status>}
      {w.running.map((r) => (
        <Status key={r.run_id} tone="accent">
          {t("development.runs", { name: r.name })}
        </Status>
      ))}
    </>
  );
}

/** What the separation does and what it does not: this is not a sandbox, and says so. */
export function HowKeptApart() {
  const t = useT();
  return (
    <Disclosure title={t("development.apartTitle")} summary={t("development.apartSummary")}>
      <ul className="dev-facts">
        {(["copy", "files", "commands", "stop"] as const).map((k) => (
          <li key={k}>{t(`development.apart.${k}`)}</li>
        ))}
      </ul>
      <p>
        <strong>{t("development.notSandbox")}</strong> {t("development.notSandboxBody")}
      </p>
      <p>
        <Link to="/permissions">{t("development.seePermissions")}</Link>
      </p>
    </Disclosure>
  );
}
