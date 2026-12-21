/** One workspace: what changed, the approved build and run actions, and where its work goes next. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ExternalLink, FolderOpen, Square, Trash2 } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { BackendReason } from "@/components/BackendReason";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Badge, Button, Page, Section, Skeleton, Status } from "@/components/ui";
import { Avatar, CompanyGate } from "@/components/work";
import { areaForPath } from "@/app/nav";
import { ActionsPanel } from "@/features/repo-actions/ActionsPanel";
import { api } from "@/lib/api";
import { devWorkspacesApi, type DevWorkspace, type WorkspacePullRequest } from "@/lib/api-dev-workspaces";
import { taskTitle } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { Changes } from "./Changes";
import { CleanUpDialog } from "./CleanUpDialog";
import { HowKeptApart, WorkspaceState } from "./DevelopmentPage";
import { isBusy, refreshEvery } from "./logic";
import "./development.css";

export function WorkspaceDetailPage() {
  const { workspaceId } = useParams();
  return <CompanyGate>{(companyId) => <Detail key={`${companyId}/${workspaceId}`} companyId={companyId} id={workspaceId ?? ""} />}</CompanyGate>;
}

function Detail({ companyId, id }: { companyId: string; id: string }) {
  const t = useT();
  const navigate = useNavigate();
  const client = useQueryClient();
  const [cleaning, setCleaning] = useState(false);
  const detail = useQuery({
    queryKey: queryKeys.devWorkspace(companyId, id),
    queryFn: () => devWorkspacesApi.get(companyId, id),
    refetchInterval: (q) => refreshEvery(q.state.data && [q.state.data.workspace]),
  });
  const open = useMutation({
    mutationFn: () => devWorkspacesApi.openFolder(companyId, id),
    onError: (e) => toast("error", t("development.openFailed"), failText(e)),
  });
  const w = detail.data?.workspace;
  const refresh = () => client.invalidateQueries({ queryKey: queryKeys.work });

  return (
    <Page
      title={w ? (taskTitle(w.task_title) ?? w.branch) : t("development.workspace")}
      description={w ? [w.project, w.repository, w.branch].filter(Boolean).join(" · ") : undefined}
      actions={
        <>
          <Link to="/development" className="btn btn-ghost">
            <ArrowLeft size={14} aria-hidden />
            <span>{t("development.all")}</span>
          </Link>
          {w && !w.missing && (
            <Button icon={FolderOpen} busy={open.isPending} onClick={() => open.mutate()}>
              {t("development.openFolder")}
            </Button>
          )}
          {w && (
            <Button variant="danger-quiet" icon={Trash2} disabled={isBusy(w)} title={isBusy(w) ? t("development.cleanUpBusy") : undefined} onClick={() => setCleaning(true)}>
              {t(w.missing ? "development.takeOffList" : "development.cleanUp")}
            </Button>
          )}
        </>
      }
    >
      {detail.error && <LoadProblem error={detail.error} title={t("development.loadFailed")} onRetry={() => void detail.refetch()} />}
      {detail.isPending && <Skeleton lines={6} />}
      {detail.data && w && (
        <>
          <Summary workspace={w} onChanged={refresh} />
          {w.missing ? (
            <p className="muted">{t("development.folderGoneBody")}</p>
          ) : (
            <>
              <Section title={t("development.changes")} count={w.changed_files ?? undefined} description={t("development.changesHelp")}>
                {w.problem ? (
                  <p className="tone-danger selectable">
                    <BackendReason text={w.problem} />
                  </p>
                ) : (
                  <Changes companyId={companyId} detail={detail.data} />
                )}
              </Section>
              <Section title={t("development.actions")}>
                {w.can_run_actions && w.repository_id && w.task_id ? (
                  <ActionsPanel repositoryId={w.repository_id} repositoryName={w.repository} taskId={w.task_id} onChanged={() => void refresh()} />
                ) : (
                  <p className="muted">{t("development.noActionsHere")}</p>
                )}
              </Section>
            </>
          )}
          <HowKeptApart />
        </>
      )}
      {cleaning && w && (
        <CleanUpDialog
          companyId={companyId}
          workspace={w}
          onClose={() => setCleaning(false)}
          onDone={() => {
            void navigate("/development");
            // The page left behind must not ask for a workspace that is gone.
            client.removeQueries({ queryKey: queryKeys.devWorkspace(companyId, id) });
            void client.invalidateQueries({ queryKey: ["repo-actions"] });
            void refresh();
          }}
        />
      )}
    </Page>
  );
}

/** Who works here, what is going on, and links to the task, its requests, its pull request and its tests. */
function Summary({ workspace: w, onChanged }: { workspace: DevWorkspace; onChanged: () => void }) {
  const t = useT();
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => toast("success", t("development.stopping"), t("development.stoppingBody")),
    onError: (e) => toast("error", t("development.stopFailed"), failText(e)),
    onSettled: onChanged,
  });
  return (
    <section className="panel">
      <div className="panel-body dev-summary">
        <div className="dev-summary-line">
          {w.employee_name && (
            <>
              <Avatar id={w.employee_id ?? undefined} name={w.employee_name} size="sm" />
              <Link to={`/employees/${w.employee_id}`} className="strong-link">
                {w.employee_name}
              </Link>
            </>
          )}
          <WorkspaceState workspace={w} />
          {!w.missing && !w.problem && !isBusy(w) && <Status tone="neutral">{t("development.quiet")}</Status>}
          {w.working_run && (
            <Button size="sm" variant="danger-quiet" icon={Square} busy={stop.isPending} onClick={() => stop.mutate(w.working_run!)}>
              {t("development.stopWork")}
            </Button>
          )}
        </div>
        <nav className="dev-summary-line" aria-label={t("development.links")}>
          {w.task_id && <Link to={`/tasks/${w.task_id}`}>{t("development.task")}</Link>}
          {w.approvals_waiting > 0 ? (
            <Link to="/reviews">
              <Badge tone="warn">{plural("development.waiting", w.approvals_waiting)}</Badge>
            </Link>
          ) : (
            <Link to="/reviews">{t("development.approvals")}</Link>
          )}
          <PullRequestLink pr={w.pull_request} />
          {areaForPath("/testing")?.status === "live" && <Link to="/testing">{t("development.tests")}</Link>}
        </nav>
        <p className="muted mono selectable dev-path">{w.folder}</p>
      </div>
    </section>
  );
}

function PullRequestLink({ pr }: { pr: WorkspacePullRequest | null }) {
  const t = useT();
  if (!pr) return <span className="muted">{t("development.noPr")}</span>;
  const label = pr.number === null ? t("development.prPrepared") : t(`development.pr.${pr.state}`, { number: pr.number });
  if (!pr.url) return <span>{label}</span>;
  return (
    <a href={pr.url} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label })}>
      {label} <ExternalLink size={12} aria-hidden />
    </a>
  );
}
