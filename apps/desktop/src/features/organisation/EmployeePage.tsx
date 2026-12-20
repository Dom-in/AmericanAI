import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { TaskBriefRow } from "@/features/companies/TaskBriefRow";
import { RunRow } from "@/components/work";
import { EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { api, type EmployeeProfileView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useEmployeeProfile, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { ROLE_LABEL } from "@/lib/work";
import { LessonsPanel } from "./LessonsPanel";
import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { ContextMeter } from "@/features/context-meter/ContextMeter";
import { WakeRulesPanel } from "@/features/pauses/WakeRulesPanel";
import { FallbackChainEditor } from "@/features/fallback-blocks/FallbackChainEditor";
import { fallbackChainApi } from "@/lib/api-staffing";
import { t as tt } from "@/lib/i18n";
import { EditEmployeeDialog } from "./EditEmployeeDialog";
import { EmployeeAbilitiesPanel } from "./EmployeeAbilitiesPanel";
import { PlanFirstSetting } from "@/features/plan-first/PlanFirstSetting";
import { EmployeeDetailsPanel, type EmployeeAction } from "./EmployeeDetailsPanel";
import { EmployeeHistoryPanels } from "./EmployeeHistoryPanels";

export function EmployeePage() {
  const { employeeId } = useParams();
  const profile = useEmployeeProfile(employeeId ?? null);
  const p = profile.data;

  return (
    <Page
      title={p ? p.employee.name : tt("org.employee")}
      description={p ? `${p.employee.title} · ${ROLE_LABEL[p.employee.role_kind]} at ${p.company_name}` : undefined}
      actions={
        <Link to="/employees" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>{tt("org.allEmployees")}</span>
        </Link>
      }
    >
      {profile.error && <ErrorState error={profile.error} title={tt("org.employeeLoadFailed")} onRetry={() => void profile.refetch()} />}
      {profile.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {p && <Profile view={p} />}
    </Page>
  );
}

function Profile({ view }: { view: EmployeeProfileView }) {
  const e = view.employee;
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [retiring, setRetiring] = useState(false);
  const [failure, setFailure] = useState<{ what: string; error: Error } | null>(null);
  const org = useOrgView(e.company_id, false);
  const retired = e.status === "retired";

  const act = useMutation({
    mutationFn: ({ run }: EmployeeAction) => run(),
    onMutate: () => setFailure(null),
    onSuccess: (_employee, { what }) => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", what);
      setRetiring(false);
    },
    // The organisation crate's own explanation (span of control, cycles, open work...) is shown as it is.
    onError: (error, { refused }) => {
      setFailure({ what: refused, error });
      setRetiring(false);
    },
  });
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onError: (err) => toast("error", tt("org.stopFailed"), err.message),
  });

  const names = new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name] as const));

  return (
    <>
      {failure && <ErrorState error={failure.error} title={failure.what} />}
      <div className="profile-grid">
        <EmployeeDetailsPanel view={view} org={org.data} busy={act.isPending} onAct={(action) => act.mutate(action)} onEdit={() => setEditing(true)} onRetire={() => setRetiring(true)} />
        <EmployeeAbilitiesPanel view={view} />
      </div>

      <Panel title={tt("tasks.runs")} flush>
        {view.recent_runs.length === 0 && !view.current_run ? (
          <EmptyState compact title={tt("org.noRuns")}>
            <p>{tt("org.noRunsBody", { name: e.name })}</p>
          </EmptyState>
        ) : (
          <ul className="run-list">
            {(view.current_run ? [view.current_run, ...view.recent_runs.filter((r) => r.id !== view.current_run?.id)] : view.recent_runs).map((r) => (
              <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
            ))}
          </ul>
        )}
      </Panel>

      <ContextMeter target={{ employee: e.id }} />

      <Panel title={tt("org.openTasks")} flush>
        {view.open_tasks.length === 0 ? (
          <EmptyState compact title={tt("org.noOpenTasks")} />
        ) : (
          <ul className="link-list">
            {view.open_tasks.map((t) => (
              <TaskBriefRow key={t.id} task={t} />
            ))}
          </ul>
        )}
      </Panel>

      <Panel title={tt("planFirst.title")}>
        <PlanFirstSetting scope={{ scope: "employee", id: e.id }} />
      </Panel>

      <LessonsPanel employeeId={e.id} name={e.name} names={names} />

      {!retired && (
        <Panel title={tt("companies.chainPanelTitle")}>
          <FallbackChainEditor api={fallbackChainApi} employeeId={e.id} onSaved={() => void client.invalidateQueries({ queryKey: queryKeys.staffing })} />
        </Panel>
      )}

      {!retired && <ExtensionGrantsPanel companyId={e.company_id} employeeId={e.id} name={e.name} />}
      {!retired && <WakeRulesPanel employeeId={e.id} />}

      <EmployeeHistoryPanels view={view} />

      {editing && <EditEmployeeDialog employee={e} onClose={() => setEditing(false)} />}
      <ConfirmDialog
        open={retiring}
        onClose={() => setRetiring(false)}
        onConfirm={() => act.mutate({ what: tt("org.retired", { name: e.name }), refused: tt("org.retireRefused"), run: () => api.employeeRetire(e.id) })}
        title={tt("org.retireTitle", { name: e.name })}
        confirmLabel={tt("org.retire")}
        danger
        busy={act.isPending}
      >
        <p>{tt("org.retireBody")}</p>
      </ConfirmDialog>
    </>
  );
}
