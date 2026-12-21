import { Pencil } from "lucide-react";
import { Link } from "react-router";
import { AgentStatusMark, Avatar, EmploymentMark } from "@/components/work";
import { Badge, Button, Panel } from "@/components/ui";
import { api, type Employee, type EmployeeProfileView, type OrgView } from "@/lib/api";
import { formatDateTime, formatRelative } from "@/lib/format";
import { ROLE_LABEL } from "@/lib/work";
import { EmployeePauseButton, EmployeePausedMark } from "@/features/pauses/EmployeePause";
import { t as tt } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";
import { lastActiveAt } from "./people";

/** A change to the employee: `what` is toasted on success, `refused` titles the error otherwise. */
export interface EmployeeAction {
  what: string;
  refused: string;
  run: () => Promise<Employee>;
}

interface HeadProps {
  view: EmployeeProfileView;
  org: OrgView | undefined;
  busy: boolean;
  onAct: (action: EmployeeAction) => void;
}

/** Head of the profile: who this is, what state they are in and the everyday actions. */
export function EmployeeHero({ view, org, busy, onAct, onEdit, onBringBack }: HeadProps & { onEdit: () => void; onBringBack: () => void }) {
  const e = view.employee;
  const retired = e.status === "retired";
  return (
    <section className="employee-hero">
      <Avatar id={e.id} name={e.name} size="lg" />
      <div className="employee-hero-text">
        <h2>{e.title}</h2>
        {e.description && <p className="selectable">{e.description}</p>}
        <div className="profile-marks">
          {!(view.current_run && e.status === "working") && <EmploymentMark status={e.status} />}
          {view.current_run && <AgentStatusMark status={view.current_run.status} />}
          <Badge>{ROLE_LABEL[e.role_kind]}</Badge>
          <EmployeePausedMark employee={e} names={{ company: view.company_name, departments: new Map((org?.departments ?? []).map((d) => [d.id, templateText(d.name)] as const)) }} />
        </div>
      </div>
      <div className="profile-actions">
        {retired && (
          <Button size="sm" variant="primary" onClick={onBringBack} busy={busy}>
            {tt("org.reinstate")}
          </Button>
        )}
        {e.status === "suspended" && (
          <Button size="sm" variant="primary" onClick={() => onAct({ what: tt("org.reinstated", { name: e.name }), refused: tt("org.reinstateRefused"), run: () => api.employeeReinstate(e.id) })} busy={busy}>
            {tt("org.reinstate")}
          </Button>
        )}
        <Button size="sm" icon={Pencil} onClick={onEdit} why={retired && tt("whyOff.left")}>
          {tt("common.edit")}
        </Button>
        <EmployeePauseButton employee={e} disabled={retired} />
      </div>
    </section>
  );
}

/** Department and manager, which can be changed here, and the lines around them. */
export function EmployeeDetailsPanel({ view, org, busy, onAct }: HeadProps) {
  const e = view.employee;
  const retired = e.status === "retired";
  const others = (org?.employees ?? []).filter((r) => r.employee.id !== e.id);
  const lastActive = lastActiveAt(view);

  return (
    <Panel title={tt("companyScreens.placeInCompany")}>
      <dl className="dl">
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
                {templateText(d.name)}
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
        <dd>{lastActive ? formatRelative(lastActive) : <span className="muted">{tt("org.never")}</span>}</dd>
      </dl>
    </Panel>
  );
}
