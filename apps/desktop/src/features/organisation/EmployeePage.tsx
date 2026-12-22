import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Files } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Spot } from "@/components/Spot";
import { TaskBriefRow } from "@/features/companies/TaskBriefRow";
import { RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { api, type EmployeeProfileView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useEmployeeProfile, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { ROLE_LABEL } from "@/lib/work";
import { LessonsPanel } from "./LessonsPanel";
import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { EmployeePlanNote } from "@/features/chatgpt-sign-in";
import { LimitBackup } from "@/features/limit-backup/LimitBackup";
import { ContextMeter } from "@/features/context-meter/ContextMeter";
import { WakeRulesPanel } from "@/features/pauses/WakeRulesPanel";
import { FallbackChainEditor } from "@/features/fallback-blocks/FallbackChainEditor";
import { fallbackChainApi } from "@/lib/api-staffing";
import { t as tt } from "@/lib/i18n";
import { ComebackDialog } from "./ComebackDialog";
import { EditEmployeeDialog } from "./EditEmployeeDialog";
import { EmployeeAbilitiesPanel } from "./EmployeeAbilitiesPanel";
import { BossAppPanel } from "@/features/company-wizard/BossAppPanel";
import { PlanFirstSetting } from "@/features/plan-first/PlanFirstSetting";
import { ThinkingControl } from "@/features/thinking/ThinkingControl";
import { EmployeeDetailsPanel, EmployeeHero, type EmployeeAction } from "./EmployeeDetailsPanel";
import { EmployeeHistoryPanels } from "./EmployeeHistoryPanels";
import "./employee.css";

export function EmployeePage() {
  const { employeeId } = useParams();
  const profile = useEmployeeProfile(employeeId ?? null);
  const p = profile.data;

  return (
    <Page
      title={p ? p.employee.name : tt("org.employee")}
      description={p ? tt("org.roleAtCompany", { title: p.employee.title, role: ROLE_LABEL[p.employee.role_kind], company: p.company_name }) : undefined}
      actions={
        <>
          {p && (
            <Link to={`/files?employee=${p.employee.id}`} className="btn btn-ghost">
              <Files size={14} aria-hidden />
              <span>{tt("fileLibrary.title")}</span>
            </Link>
          )}
          <Link to="/employees" className="btn btn-ghost">
            <ArrowLeft size={14} aria-hidden />
            <span>{tt("org.allEmployees")}</span>
          </Link>
        </>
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
  const [returning, setReturning] = useState(false);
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
      <EmployeeHero view={view} org={org.data} busy={act.isPending} onAct={(action) => act.mutate(action)} onEdit={() => setEditing(true)} onBringBack={() => setReturning(true)} />
      {!retired && <EmployeePlanNote employeeId={e.id} name={e.name} profile={view} />}
      {!retired && <LimitBackup employeeId={e.id} />}
      {failure && <ErrorState error={failure.error} title={failure.what} />}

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

      <div className="profile-grid">
        <EmployeeAbilitiesPanel view={view} />
        <EmployeeDetailsPanel view={view} org={org.data} busy={act.isPending} onAct={(action) => act.mutate(action)} />
      </div>

      <Disclosure title={tt("org.lessons")} summary={tt("companyScreens.lessonsHint")}>
        <LessonsPanel employeeId={e.id} name={e.name} names={names} />
      </Disclosure>
      {!retired && e.role_kind === "ceo" && <BossAppPanel companyId={e.company_id} employeeId={e.id} name={e.name} />}
      {!retired && (
        <Disclosure title={tt("companies.chainPanelTitle")} summary={tt("companyScreens.modelsHint")}>
          <FallbackChainEditor api={fallbackChainApi} employeeId={e.id} onSaved={() => void client.invalidateQueries({ queryKey: queryKeys.staffing })} />
        </Disclosure>
      )}
      {!retired && <ThinkingControl scope={{ scope: "employee", id: e.id }} />}
      <Disclosure title={tt("planFirst.title")} summary={tt("companyScreens.planFirstHint")}>
        <PlanFirstSetting scope={{ scope: "employee", id: e.id }} />
      </Disclosure>
      {!retired && (
        <Disclosure title={tt("companyScreens.extensionsTitle")} summary={tt("companyScreens.extensionsHintPerson", { name: e.name })}>
          <ExtensionGrantsPanel companyId={e.company_id} employeeId={e.id} name={e.name} />
        </Disclosure>
      )}
      {!retired && (
        <Spot id="wake-rules">
          <Disclosure title={tt("pauses.wakeTitle")} summary={tt("companyScreens.wakeHint")}>
            <WakeRulesPanel employeeId={e.id} />
          </Disclosure>
        </Spot>
      )}
      {(view.handovers.length > 0 || view.recent_tool_calls.length > 0) && (
        <Disclosure title={tt("companyScreens.historyTitle")} summary={tt("companyScreens.historyHint")}>
          <EmployeeHistoryPanels view={view} />
        </Disclosure>
      )}
      {!retired && (
        <Disclosure title={tt("companyScreens.leaveTitle")} summary={tt("companyScreens.leaveHint", { name: e.name })}>
          <div className="quick-links">
            {e.status !== "suspended" && (
              <Button onClick={() => act.mutate({ what: tt("org.suspended", { name: e.name }), refused: tt("org.suspendRefused"), run: () => api.employeeSetStatus(e.id, "suspended") })} busy={act.isPending}>
                {tt("org.suspend")}
              </Button>
            )}
            <Button variant="danger-quiet" onClick={() => setRetiring(true)}>
              {tt("org.retire")}
            </Button>
          </div>
        </Disclosure>
      )}

      {editing && <EditEmployeeDialog employee={e} onClose={() => setEditing(false)} />}
      {returning && <ComebackDialog employee={e} org={org.data} onClose={() => setReturning(false)} />}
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
