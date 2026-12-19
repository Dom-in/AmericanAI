import { Pencil } from "lucide-react";
import { Link } from "react-router";
import { AgentStatusMark, Avatar, EmploymentMark } from "@/components/work";
import { Badge, Button } from "@/components/ui";
import { api, type Employee, type EmployeeProfileView, type OrgView } from "@/lib/api";
import { formatDateTime, formatRelative } from "@/lib/format";
import { ROLE_LABEL } from "@/lib/work";
import { EmployeePauseButton, EmployeePausedMark } from "@/features/pauses/EmployeePause";
import { t as tt } from "@/lib/i18n";

/** A change to the employee: `what` is toasted on success, `refused` titles the error otherwise. */
export interface EmployeeAction {
  what: string;
  refused: string;
  run: () => Promise<Employee>;
}

/** Head of the profile: identity, status actions, department/manager pickers and reporting lines. */
export function EmployeeDetailsPanel({
  view,
  org,
  busy,
  onAct,
  onEdit,
  onRetire,
}: {
  view: EmployeeProfileView;
  org: OrgView | undefined;
  busy: boolean;
  onAct: (action: EmployeeAction) => void;
  onEdit: () => void;
  onRetire: () => void;
}) {
  const e = view.employee;
  const retired = e.status === "retired";
  const others = (org?.employees ?? []).filter((r) => r.employee.id !== e.id);

  return (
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
            <EmployeePausedMark employee={e} names={{ company: view.company_name, departments: new Map((org?.departments ?? []).map((d) => [d.id, d.name] as const)) }} />
          </div>
        </div>
        <div className="profile-actions">
          <Button size="sm" icon={Pencil} onClick={onEdit} disabled={retired}>
            {tt("common.edit")}
          </Button>
          <EmployeePauseButton employee={e} disabled={retired} />
          {e.status === "suspended" || retired ? (
            <Button size="sm" onClick={() => onAct({ what: tt("org.reinstated", { name: e.name }), refused: tt("org.reinstateRefused"), run: () => api.employeeReinstate(e.id) })} busy={busy}>
              {tt("org.reinstate")}
            </Button>
          ) : (
            <Button size="sm" onClick={() => onAct({ what: tt("org.suspended", { name: e.name }), refused: tt("org.suspendRefused"), run: () => api.employeeSetStatus(e.id, "suspended") })} busy={busy}>
              {tt("org.suspend")}
            </Button>
          )}
          {!retired && (
            <Button size="sm" variant="danger-quiet" onClick={onRetire}>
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
              disabled={retired || busy}
              onChange={(ev) => {
                // Read now: by the time the request is sent the control shows the saved value again.
                const department = ev.target.value || null;
                onAct({ what: tt("org.departmentChanged"), refused: tt("org.departmentChangeRefused"), run: () => api.employeeMoveDepartment(e.id, department) });
              }}
            >
              <option value="">{tt("tasks.none")}</option>
              {(org?.departments ?? []).map((d) => (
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
              disabled={retired || busy}
              onChange={(ev) => {
                const manager = ev.target.value || null;
                onAct({ what: tt("org.managerChanged"), refused: tt("org.managerChangeRefused"), run: () => api.employeeChangeManager(e.id, manager) });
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
  );
}
