import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, Network, Search, UserPlus, Users } from "lucide-react";
import { useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { Dialog } from "@/components/Dialog";
import { AgentStatusMark, Avatar, CompanyGate, CompanyPicker, EmploymentMark } from "@/components/work";
import { Button, EmptyState, ErrorState, Field, Page, Panel, Segmented, Skeleton, Switch, cx } from "@/components/ui";
import { EMPLOYMENT_STATUSES, api, type Department, type EmployeeRow, type EmploymentStatus, type OrgView, type RoleKind } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { plural } from "@/lib/format";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { EMPLOYMENT, ORG_NODE_H, ORG_NODE_W, ROLE_LABEL, layoutOrgChart, orgEdgePath } from "@/lib/work";

type View = "chart" | "list";

export function OrgPage() {
  const [view, setView] = useState<View>("chart");
  const [hiring, setHiring] = useState(false);
  return (
    <Page
      wide
      title="Employees"
      description="Who works for the company, who they report to and what each of them is doing right now."
      actions={
        <>
          <CompanyPicker />
          <Segmented
            label="View"
            value={view}
            onChange={setView}
            options={[
              { value: "chart", label: "Org chart" },
              { value: "list", label: "List" },
            ]}
          />
          <Button variant="primary" icon={UserPlus} onClick={() => setHiring(true)}>
            Hire
          </Button>
        </>
      }
    >
      <CompanyGate>{(companyId) => <OrgBody companyId={companyId} view={view} hiring={hiring} onHiringChange={setHiring} />}</CompanyGate>
    </Page>
  );
}

function OrgBody({ companyId, view, hiring, onHiringChange }: { companyId: string; view: View; hiring: boolean; onHiringChange: (open: boolean) => void }) {
  const [includeRetired, setIncludeRetired] = useState(false);
  const org = useOrgView(companyId, includeRetired);

  return (
    <>
      {org.error && <ErrorState error={org.error} title="The organisation could not be loaded" onRetry={() => void org.refetch()} />}
      {org.isPending && (
        <div className="panel">
          <Skeleton lines={5} />
        </div>
      )}
      {org.data && org.data.employees.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={Users}
            title="Nobody works here yet"
            actions={
              <Button variant="primary" icon={UserPlus} onClick={() => onHiringChange(true)}>
                Hire the first employee
              </Button>
            }
          >
            <p>Hire a chief executive first; everyone else reports up to them.</p>
          </EmptyState>
        </div>
      )}
      {org.data && org.data.employees.length > 0 && (view === "chart" ? <OrgChartView org={org.data} /> : <EmployeeList org={org.data} includeRetired={includeRetired} onIncludeRetired={setIncludeRetired} />)}
      {hiring && org.data && <HireDialog companyId={companyId} org={org.data} onClose={() => onHiringChange(false)} />}
    </>
  );
}

// ---- chart --------------------------------------------------------------------

function OrgChartView({ org }: { org: OrgView }) {
  const navigate = useNavigate();
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const layout = useMemo(() => layoutOrgChart(org.chart.roots, collapsed), [org.chart.roots, collapsed]);
  const rows = useMemo(() => new Map(org.employees.map((r) => [r.employee.id, r])), [org.employees]);
  const scroller = useRef<HTMLDivElement>(null);
  // Open on the top of the company: the chief executive sits in the middle of a wide chart.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el) el.scrollLeft = (el.scrollWidth - el.clientWidth) / 2;
  }, [org.chart.company_id]);
  const toggle = (id: string) =>
    setCollapsed((s) => {
      const next = new Set(s);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  return (
    <Panel title={`${org.chart.company_name} · ${plural(org.chart.headcount, "employee")}`} flush>
      <div className="org-scroll" ref={scroller} tabIndex={0} aria-label="Organisation chart. Scroll to see the whole chart.">
        <div className="org-canvas" style={{ width: layout.width, height: layout.height }}>
          <svg className="org-lines" width={layout.width} height={layout.height} aria-hidden>
            {layout.edges.map((edge, i) => (
              <path key={i} d={orgEdgePath(edge)} />
            ))}
          </svg>
          {layout.nodes.map(({ node, x, y }) => {
            const e = node.employee;
            const run = rows.get(e.id)?.run ?? null;
            const isCollapsed = collapsed.has(e.id);
            return (
              <div key={e.id} className="org-node" style={{ left: x, top: y, width: ORG_NODE_W, height: ORG_NODE_H }}>
                <button type="button" className="org-node-main" onClick={() => navigate(`/employees/${e.id}`)} title={`${e.name}, ${e.title}`}>
                  <Avatar name={e.name} />
                  <span className="org-node-text">
                    <strong className="truncate">{e.name}</strong>
                    <small className="truncate">{e.title}</small>
                  </span>
                  <span className={cx("org-node-dot", `tone-dot-${run ? "accent" : EMPLOYMENT[e.status].tone}`)} title={run ? `Run: ${run.status.replaceAll("_", " ")}` : EMPLOYMENT[e.status].label} />
                </button>
                {node.reports.length > 0 && (
                  <button type="button" className="org-node-toggle" aria-expanded={!isCollapsed} aria-label={`${isCollapsed ? "Show" : "Hide"} ${plural(node.span, "person", "people")} under ${e.name}`} onClick={() => toggle(e.id)}>
                    {isCollapsed ? <ChevronRight size={12} aria-hidden /> : <ChevronDown size={12} aria-hidden />}
                    <span className="num">{node.span}</span>
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </Panel>
  );
}

// ---- list ---------------------------------------------------------------------

function EmployeeList({ org, includeRetired, onIncludeRetired }: { org: OrgView; includeRetired: boolean; onIncludeRetired: (v: boolean) => void }) {
  const navigate = useNavigate();
  const [text, setText] = useState("");
  const [department, setDepartment] = useState("");
  const [status, setStatus] = useState<EmploymentStatus | "">("");
  const [activity, setActivity] = useState<"" | "working" | "idle">("");

  const shown = useMemo(() => {
    const needle = text.trim().toLowerCase();
    return org.employees.filter((r) => {
      const e = r.employee;
      if (needle && !`${e.name} ${e.title} ${e.profile.skills.map((s) => s.name).join(" ")}`.toLowerCase().includes(needle)) return false;
      if (department && (department === "none" ? e.department_id !== null : e.department_id !== department)) return false;
      if (status && e.status !== status) return false;
      if (activity === "working" && !r.run) return false;
      if (activity === "idle" && r.run) return false;
      return true;
    });
  }, [org.employees, text, department, status, activity]);

  return (
    <section className="panel">
      <header className="panel-head">
        <div className="toolbar">
          <label className="search">
            <Search size={14} aria-hidden />
            <span className="sr-only">Search employees</span>
            <input className="input" placeholder="Name, title or skill" value={text} onChange={(e) => setText(e.target.value)} />
          </label>
          <select className="select" aria-label="Department" value={department} onChange={(e) => setDepartment(e.target.value)}>
            <option value="">All departments</option>
            {org.departments.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
            <option value="none">No department</option>
          </select>
          <select className="select" aria-label="Employment status" value={status} onChange={(e) => setStatus(e.target.value as EmploymentStatus | "")}>
            <option value="">Any status</option>
            {EMPLOYMENT_STATUSES.map((s) => (
              <option key={s} value={s}>
                {EMPLOYMENT[s].label}
              </option>
            ))}
          </select>
          <select className="select" aria-label="Activity" value={activity} onChange={(e) => setActivity(e.target.value as "" | "working" | "idle")}>
            <option value="">Any activity</option>
            <option value="working">Has a run in hand</option>
            <option value="idle">No run in hand</option>
          </select>
          <Switch checked={includeRetired} onChange={onIncludeRetired} label="Show retired" />
        </div>
      </header>
      <div className="panel-body panel-body-flush">
        {shown.length === 0 ? (
          <EmptyState compact title="No employees match these filters" />
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Employee</th>
                  <th>Department</th>
                  <th>Reports to</th>
                  <th>Status</th>
                  <th>Current run</th>
                  <th className="col-num">Open tasks</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((r) => (
                  <EmployeeTableRow key={r.employee.id} row={r} onOpen={() => navigate(`/employees/${r.employee.id}`)} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
      <footer className="table-foot">
        {shown.length} of {plural(org.employees.length, "employee")}
      </footer>
    </section>
  );
}

function EmployeeTableRow({ row, onOpen }: { row: EmployeeRow; onOpen: () => void }) {
  const e = row.employee;
  return (
    <tr className={cx("is-clickable", e.status === "retired" && "is-dim")} onClick={onOpen}>
      <td>
        <div className="person-cell">
          <Avatar name={e.name} />
          <div className="cell-stack">
            <Link to={`/employees/${e.id}`} className="strong-link truncate" onClick={(ev) => ev.stopPropagation()}>
              {e.name}
            </Link>
            <small className="truncate">
              {e.title} · {ROLE_LABEL[e.role_kind]}
            </small>
          </div>
        </div>
      </td>
      <td>{row.department_name ?? <span className="muted">None</span>}</td>
      <td>{row.manager_name ?? <span className="muted">Nobody</span>}</td>
      <td>
        <EmploymentMark status={e.status} />
      </td>
      <td>{row.run ? <AgentStatusMark status={row.run.status} title={row.run.task_title ?? undefined} /> : <span className="muted">None</span>}</td>
      <td className="col-num">{row.open_tasks}</td>
    </tr>
  );
}

// ---- hire ---------------------------------------------------------------------

const ROLE_KINDS: readonly RoleKind[] = ["specialist", "manager", "director", "ceo"];

export function HireDialog({ companyId, org, onClose }: { companyId: string; org: OrgView; onClose: () => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const active = org.employees.filter((r) => r.employee.status !== "retired");
  const [name, setName] = useState("");
  const [title, setTitle] = useState("");
  const [role, setRole] = useState<RoleKind>(active.length === 0 ? "ceo" : "specialist");
  const [department, setDepartment] = useState("");
  const [manager, setManager] = useState(active.find((r) => r.employee.role_kind === "ceo")?.employee.id ?? "");
  const [description, setDescription] = useState("");
  const [skills, setSkills] = useState("");
  const [submitted, setSubmitted] = useState(false);

  const hire = useMutation({
    mutationFn: () =>
      api.employeeHire({
        company_id: companyId,
        name: name.trim(),
        title: title.trim(),
        role_kind: role,
        department_id: department || null,
        manager_id: manager || null,
        description: description.trim(),
        profile: {
          skills: skills
            .split(",")
            .map((s) => s.trim())
            .filter(Boolean)
            .map((s) => ({ name: s, level: 3 })),
        },
      }),
    onSuccess: (employee) => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", `${employee.name} hired`, employee.title);
      onClose();
      navigate(`/employees/${employee.id}`);
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (!name.trim() || !title.trim()) return;
    hire.mutate();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Hire an employee"
      description="A persistent AI employee with a role and a place in the reporting line."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="hire-employee" busy={hire.isPending}>
            Hire
          </Button>
        </>
      }
    >
      <form id="hire-employee" className="form" onSubmit={submit}>
        <div className="form-row">
          <Field label="Name" error={submitted && !name.trim() ? "Give the employee a name." : null}>
            {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
          </Field>
          <Field label="Job title" error={submitted && !title.trim() ? "Give the employee a job title." : null}>
            {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...p} />}
          </Field>
        </div>
        <div className="form-row form-row-3">
          <Field label="Level">
            {(p) => (
              <select className="select" value={role} onChange={(e) => setRole(e.target.value as RoleKind)} {...p}>
                {ROLE_KINDS.map((k) => (
                  <option key={k} value={k}>
                    {ROLE_LABEL[k]}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="Department" optional>
            {(p) => (
              <select className="select" value={department} onChange={(e) => setDepartment(e.target.value)} {...p}>
                <option value="">None</option>
                {org.departments.map((d: Department) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="Reports to" optional>
            {(p) => (
              <select className="select" value={manager} onChange={(e) => setManager(e.target.value)} {...p}>
                <option value="">Nobody</option>
                {active.map((r) => (
                  <option key={r.employee.id} value={r.employee.id}>
                    {r.employee.name} ({r.employee.title})
                  </option>
                ))}
              </select>
            )}
          </Field>
        </div>
        <Field label="Skills" optional hint="Separated by commas. Used to suggest who should take a task.">
          {(p) => <input className="input" value={skills} onChange={(e) => setSkills(e.target.value)} placeholder="research, writing" {...p} />}
        </Field>
        <Field label="What they are responsible for" optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {hire.error && <ErrorState compact error={hire.error} title="This hire was refused" />}
      </form>
    </Dialog>
  );
}

// ---- departments ----------------------------------------------------------------

export function DepartmentsPage() {
  const [creating, setCreating] = useState(false);
  return (
    <Page
      title="Departments"
      description="How the company is divided, who heads each part and how many people work in it."
      actions={
        <>
          <CompanyPicker />
          <Button variant="primary" icon={Network} onClick={() => setCreating(true)}>
            New department
          </Button>
        </>
      }
    >
      <CompanyGate>{(companyId) => <DepartmentsBody companyId={companyId} creating={creating} onCreatingChange={setCreating} />}</CompanyGate>
    </Page>
  );
}

function DepartmentsBody({ companyId, creating, onCreatingChange }: { companyId: string; creating: boolean; onCreatingChange: (open: boolean) => void }) {
  const org = useOrgView(companyId, false);
  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  const deptNames = useMemo(() => new Map((org.data?.chart.departments ?? []).map((d) => [d.id, d.name])), [org.data]);
  const list = org.data?.chart.departments ?? [];
  return (
    <>
      {org.error && <ErrorState error={org.error} title="Departments could not be loaded" onRetry={() => void org.refetch()} />}
      {org.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {org.data && list.length === 0 && (
        <div className="panel">
          <EmptyState icon={Network} title="No departments" actions={<Button onClick={() => onCreatingChange(true)}>Create a department</Button>}>
            <p>Departments are optional. Employees without one simply report to their manager.</p>
          </EmptyState>
        </div>
      )}
      {list.length > 0 && (
        <section className="panel">
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Department</th>
                  <th>Part of</th>
                  <th>Head</th>
                  <th className="col-num">People</th>
                </tr>
              </thead>
              <tbody>
                {list.map((d) => (
                  <tr key={d.id}>
                    <td>{d.name}</td>
                    <td>{d.parent_id ? (deptNames.get(d.parent_id) ?? "Unknown") : <span className="muted">Top level</span>}</td>
                    <td>{d.head_id ? <Link to={`/employees/${d.head_id}`} className="link-btn">{names.get(d.head_id) ?? "Unknown"}</Link> : <span className="muted">No head</span>}</td>
                    <td className="col-num">{d.headcount}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
      {creating && org.data && <DepartmentDialog companyId={companyId} departments={org.data.departments} onClose={() => onCreatingChange(false)} />}
    </>
  );
}

function DepartmentDialog({ companyId, departments, onClose }: { companyId: string; departments: readonly Department[]; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [parent, setParent] = useState("");
  const [description, setDescription] = useState("");
  const create = useMutation({
    mutationFn: () => api.departmentCreate({ company_id: companyId, name: name.trim(), parent_id: parent || null, description: description.trim() }),
    onSuccess: (d) => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", `Department "${d.name}" created`);
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="New department"
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="new-department" busy={create.isPending} disabled={!name.trim()}>
            Create
          </Button>
        </>
      }
    >
      <form
        id="new-department"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <Field label="Name">{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}</Field>
        <Field label="Part of" optional>
          {(p) => (
            <select className="select" value={parent} onChange={(e) => setParent(e.target.value)} {...p}>
              <option value="">Top level</option>
              {departments.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="Description" optional>
          {(p) => <textarea className="textarea" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {create.error && <ErrorState compact error={create.error} title="The department could not be created" />}
      </form>
    </Dialog>
  );
}
