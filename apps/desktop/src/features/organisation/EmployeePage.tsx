import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Pencil } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { TaskBriefRow } from "@/features/companies/CompaniesPage";
import { AgentStatusMark, Avatar, EmploymentMark, RiskMark, RunRow } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Field, Page, Panel, Skeleton } from "@/components/ui";
import { api, type Employee, type EmployeeProfileView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative, humanize } from "@/lib/format";
import { useEmployeeProfile, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { ROLE_LABEL, handoverReasonText } from "@/lib/work";
import { LessonsPanel } from "./LessonsPanel";
import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { t as tt } from "@/lib/i18n";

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
    mutationFn: ({ run }: { what: string; refused: string; run: () => Promise<Employee> }) => run(),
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

  const others = (org.data?.employees ?? []).filter((r) => r.employee.id !== e.id);
  const names = new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name] as const));

  return (
    <>
      {failure && <ErrorState error={failure.error} title={failure.what} />}
      <div className="profile-grid">
        <section className="panel">
          <div className="panel-body profile-head">
            <Avatar name={e.name} size="lg" />
            <div className="profile-head-text">
              <h2>{e.name}</h2>
              <p className="muted">{e.title}</p>
              <div className="profile-marks">
                <EmploymentMark status={e.status} />
                {view.current_run && <AgentStatusMark status={view.current_run.status} />}
                <Badge>{ROLE_LABEL[e.role_kind]}</Badge>
              </div>
            </div>
            <div className="profile-actions">
              <Button size="sm" icon={Pencil} onClick={() => setEditing(true)} disabled={retired}>
                {tt("common.edit")}
              </Button>
              {e.status === "suspended" || retired ? (
                <Button size="sm" onClick={() => act.mutate({ what: tt("org.reinstated", { name: e.name }), refused: tt("org.reinstateRefused"), run: () => api.employeeReinstate(e.id) })} busy={act.isPending}>
                  {tt("org.reinstate")}
                </Button>
              ) : (
                <Button size="sm" onClick={() => act.mutate({ what: tt("org.suspended", { name: e.name }), refused: tt("org.suspendRefused"), run: () => api.employeeSetStatus(e.id, "suspended") })} busy={act.isPending}>
                  {tt("org.suspend")}
                </Button>
              )}
              {!retired && (
                <Button size="sm" variant="danger-quiet" onClick={() => setRetiring(true)}>
                  {tt("org.retire")}
                </Button>
              )}
            </div>
          </div>
          <div className="panel-body">
            <dl className="dl">
              <dt>{tt("org.responsibleForShort")}</dt>
              <dd className="selectable">{e.description || <span className="muted">{tt("org.notDescribed")}</span>}</dd>
              <dt>{tt("org.department")}</dt>
              <dd>
                <select
                  className="select select-inline"
                  aria-label={tt("org.department")}
                  value={e.department_id ?? ""}
                  disabled={retired || act.isPending}
                  onChange={(ev) => {
                    // Read now: by the time the request is sent the control shows the saved value again.
                    const department = ev.target.value || null;
                    act.mutate({ what: tt("org.departmentChanged"), refused: tt("org.departmentChangeRefused"), run: () => api.employeeMoveDepartment(e.id, department) });
                  }}
                >
                  <option value="">{tt("tasks.none")}</option>
                  {(org.data?.departments ?? []).map((d) => (
                    <option key={d.id} value={d.id}>
                      {d.name}
                    </option>
                  ))}
                </select>
              </dd>
              <dt>{tt("org.reportsTo")}</dt>
              <dd>
                <select
                  className="select select-inline"
                  aria-label={tt("org.manager")}
                  value={e.manager_id ?? ""}
                  disabled={retired || act.isPending}
                  onChange={(ev) => {
                    const manager = ev.target.value || null;
                    act.mutate({ what: tt("org.managerChanged"), refused: tt("org.managerChangeRefused"), run: () => api.employeeChangeManager(e.id, manager) });
                  }}
                >
                  <option value="">{tt("tasks.nobody")}</option>
                  {others.map((r) => (
                    <option key={r.employee.id} value={r.employee.id}>
                      {r.employee.name} ({r.employee.title})
                    </option>
                  ))}
                </select>
              </dd>
              <dt>{tt("org.chain")}</dt>
              <dd>
                {view.chain_of_command.length === 0 ? (
                  <span className="muted">{tt("org.topOfCompany")}</span>
                ) : (
                  view.chain_of_command.map((m, i) => (
                    <span key={m.id}>
                      {i > 0 && " → "}
                      <Link to={`/employees/${m.id}`} className="link-btn">
                        {m.name}
                      </Link>
                    </span>
                  ))
                )}
              </dd>
              <dt>{tt("org.directReports")}</dt>
              <dd>
                {view.direct_reports.length === 0 ? (
                  <span className="muted">{tt("tasks.none")}</span>
                ) : (
                  view.direct_reports.map((m, i) => (
                    <span key={m.id}>
                      {i > 0 && ", "}
                      <Link to={`/employees/${m.id}`} className="link-btn">
                        {m.name}
                      </Link>
                    </span>
                  ))
                )}
              </dd>
              <dt>{tt("org.hiredLabel")}</dt>
              <dd>{formatDateTime(e.created_at)}</dd>
              <dt>{tt("org.lastActive")}</dt>
              <dd>{e.last_active_at ? formatRelative(e.last_active_at) : <span className="muted">{tt("org.never")}</span>}</dd>
            </dl>
          </div>
        </section>

        <section className="panel">
          <header className="panel-head">
            <h2>{tt("org.abilities")}</h2>
          </header>
          <div className="panel-body">
            <dl className="dl">
              <dt>{tt("org.skills")}</dt>
              <dd className="chip-row">
                {e.profile.skills.length === 0 ? (
                  <span className="muted">{tt("org.noneRecorded")}</span>
                ) : (
                  e.profile.skills.map((s) => (
                    <span key={s.name} className="tag" title={tt("org.levelOf5", { level: s.level })}>
                      {s.name} <span className="faint num">{s.level}</span>
                    </span>
                  ))
                )}
              </dd>
              <dt>{tt("org.responsibilities")}</dt>
              <dd>
                {e.profile.responsibilities.length === 0 ? (
                  <span className="muted">{tt("org.noneRecorded")}</span>
                ) : (
                  <ul className="plain-list">
                    {e.profile.responsibilities.map((r) => (
                      <li key={r}>{r}</li>
                    ))}
                  </ul>
                )}
              </dd>
              <dt>{tt("org.mayDecide")}</dt>
              <dd>
                <RiskMark risk={e.profile.decision_authority} /> <span className="muted">{tt("org.andBelow")}</span>
              </dd>
              <dt>{tt("org.tools")}</dt>
              <dd className="chip-row">
                {view.effective_tools.length === 0 ? (
                  <span className="muted">{tt("org.noTools")}</span>
                ) : (
                  view.effective_tools.map((t) => (
                    <span key={t} className="tag mono">
                      {t}
                    </span>
                  ))
                )}
                {view.unbacked_tools.length > 0 && (
                  <span className="muted">
                    {tt("org.notInVersion")} <span className="mono">{view.unbacked_tools.join(", ")}</span>
                  </span>
                )}
              </dd>
              <dt>{tt("org.modelPolicy")}</dt>
              <dd>
                {tt("org.tierPreferred", { tier: e.profile.model_policy.preferred_tier })}
                {e.profile.model_policy.requires_tools ? ` · ${tt("org.needsTools")}` : ""}
                {e.profile.model_policy.requires_vision ? ` · ${tt("org.needsVision")}` : ""}
                {e.profile.model_policy.allow_local_only ? ` · ${tt("org.localOnly")}` : ""}
                {e.profile.model_policy.preferred_models.length > 0 ? ` · ${tt("org.prefers", { list: e.profile.model_policy.preferred_models.join(", ") })}` : ""}
              </dd>
              {view.workload && (
                <>
                  <dt>{tt("org.workload")}</dt>
                  <dd className="num">
                    {tt("org.workloadLine", { active: view.workload.active, completed: view.workload.completed, failed: view.workload.failed })}
                    {view.workload.overdue > 0 ? ` · ${tt("org.overdue", { n: view.workload.overdue })}` : ""}
                  </dd>
                </>
              )}
            </dl>
          </div>
        </section>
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

      <LessonsPanel employeeId={e.id} name={e.name} names={names} />

      {!retired && <ExtensionGrantsPanel companyId={e.company_id} employeeId={e.id} name={e.name} />}

      {view.handovers.length > 0 && (
        <Panel title={tt("org.handovers")} flush>
          <ul className="fact-list">
            {view.handovers.map((h) => (
              <li key={`${h.run_id}-${h.at}`}>
                <span>
                  {handoverReasonText(h.reason)}
                  {h.from_model ? (
                    <>
                      {" "}
                      {tt("org.from")} <span className="mono">{h.from_model.model_id}</span>
                    </>
                  ) : null}
                </span>
                <span className="faint num">
                  {tt("ui.step", { n: h.steps_taken })} · {formatRelative(h.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      {view.recent_tool_calls.length > 0 && (
        <Panel title={tt("org.recentToolCalls")} flush>
          <ul className="fact-list">
            {view.recent_tool_calls.map((c) => (
              <li key={c.id}>
                <span className="truncate">
                  <span className="mono">{c.tool}</span> <span className="muted selectable">{c.summary}</span>
                </span>
                <span className="faint">
                  {humanize(c.decision)} · {humanize(c.outcome)} · {formatRelative(c.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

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

function EditEmployeeDialog({ employee, onClose }: { employee: Employee; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(employee.name);
  const [title, setTitle] = useState(employee.title);
  const [description, setDescription] = useState(employee.description);
  const save = useMutation({
    mutationFn: () => api.employeeUpdate(employee.id, { name: name.trim(), title: title.trim(), description: description.trim() }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", tt("org.employeeUpdated"));
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("org.editEmployee", { name: employee.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="edit-employee" busy={save.isPending}>
            {tt("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="edit-employee"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <div className="form-row">
          <Field label={tt("org.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
          <Field label={tt("org.jobTitle")}>{(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...p} />}</Field>
        </div>
        <Field label={tt("org.responsibleFor")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={tt("org.changeRefused")} />}
      </form>
    </Dialog>
  );
}
