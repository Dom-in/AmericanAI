import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, Network, PenLine, UserPlus, Users } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Avatar, CompanyGate, CompanyPicker } from "@/components/work";
import { Button, EmptyState, ErrorState, Field, Page, Panel, Segmented, Skeleton, StatusDot } from "@/components/ui";
import { api, type Department, type OrgView, type RoleKind } from "@/lib/api";
import { hireApi } from "@/lib/api-jobs";
import { queryKeys } from "@/lib/events";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { hireOrg } from "@/features/hire-by-describing/logic";
import { HireByDescribing } from "@/features/hire-by-describing/HireByDescribing";
import { SuggestedHiresPanel } from "@/features/hire-from-profile/SuggestedHires";
import { PeopleList } from "./PeopleList";
import { TeamMap } from "./TeamMap";
import { AGENT_STATUS, EMPLOYMENT, ORG_NODE_H, ORG_NODE_W, ROLE_LABEL, layoutOrgChart, orgEdgePath } from "@/lib/work";
import { t as tt } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";

type View = "chart" | "map" | "list";

export function OrgPage() {
  const [params, setParams] = useSearchParams();
  const [view, setView] = useState<View>("list");
  const [hiring, setHiring] = useState(false);
  // The button beside a refusal leads to the map, where Start is, or to hiring.
  useEffect(() => {
    if (params.get("view") === "map") setView("map");
    else if (params.get("hire") === "1") setHiring(true);
    else return;
    setParams({}, { replace: true });
  }, [params, setParams]);
  const [describing, setDescribing] = useState(false);
  return (
    <Page
      wide
      title={tt("org.employees")}
      description={tt("org.employeesDesc")}
      actions={
        <>
          <CompanyPicker />
          <Segmented
            label={tt("org.view")}
            value={view}
            onChange={setView}
            options={[
              { value: "list", label: tt("org.list") },
              { value: "chart", label: tt("org.orgChart") },
              { value: "map", label: tt("org.map") },
            ]}
          />
          <Button icon={PenLine} onClick={() => setDescribing(true)}>
            {tt("hireByDescribing.open")}
          </Button>
          <Button variant="primary" icon={UserPlus} onClick={() => setHiring(true)}>
            {tt("org.hire")}
          </Button>
        </>
      }
    >
      <CompanyGate>{(companyId) => <OrgBody companyId={companyId} view={view} hiring={hiring} onHiringChange={setHiring} describing={describing} onDescribingChange={setDescribing} />}</CompanyGate>
    </Page>
  );
}

interface OrgBodyProps {
  companyId: string;
  view: View;
  hiring: boolean;
  onHiringChange: (open: boolean) => void;
  describing: boolean;
  onDescribingChange: (open: boolean) => void;
}

function OrgBody({ companyId, view, hiring, onHiringChange, describing, onDescribingChange }: OrgBodyProps) {
  const [includeRetired, setIncludeRetired] = useState(false);
  const org = useOrgView(companyId, includeRetired);

  return (
    <>
      {org.error && <ErrorState error={org.error} title={tt("org.loadFailed")} onRetry={() => void org.refetch()} />}
      {org.isPending && (
        <div className="panel">
          <Skeleton lines={5} />
        </div>
      )}
      {org.data && org.data.employees.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={Users}
            title={tt("org.nobodyYet")}
            actions={
              <Button variant="primary" icon={UserPlus} onClick={() => onHiringChange(true)}>
                {tt("org.hireFirst")}
              </Button>
            }
          >
            <p>{tt("org.hireCeoFirst")}</p>
          </EmptyState>
        </div>
      )}
      {org.data && <SuggestedHires companyId={companyId} org={org.data} />}
      {org.data && org.data.employees.length > 0 && (view === "chart" ? <OrgChartView org={org.data} /> : view === "map" ? <TeamMap org={org.data} /> : <PeopleList org={org.data} includeRetired={includeRetired} onIncludeRetired={setIncludeRetired} />)}
      {hiring && org.data && <HireDialog companyId={companyId} org={org.data} onClose={() => onHiringChange(false)} />}
      {describing && org.data && <HireByDescribing companyId={companyId} org={org.data} onClose={() => onDescribingChange(false)} />}
    </>
  );
}

/** Colleagues the employees propose to hire, while there are any. */
function SuggestedHires({ companyId, org }: { companyId: string; org: OrgView }) {
  const client = useQueryClient();
  const team = useMemo(() => hireOrg(companyId, org), [companyId, org]);
  return (
    <SuggestedHiresPanel
      key={companyId}
      hideEmpty
      api={hireApi}
      org={team}
      onDecided={() => {
        for (const queryKey of [queryKeys.org, queryKeys.companies]) void client.invalidateQueries({ queryKey });
      }}
    />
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
    <Panel title={`${org.chart.company_name} · ${tt("org.nEmployees", { count: org.chart.headcount })}`} flush>
      <div className="org-scroll" ref={scroller} tabIndex={0} aria-label={tt("org.chartAria")}>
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
                  <Avatar id={e.id} name={e.name} />
                  <span className="org-node-text">
                    <strong className="truncate">{e.name}</strong>
                    <small className="truncate">{e.title}</small>
                  </span>
                  <span className="org-node-dot" title={run ? tt("org.runStatus", { status: AGENT_STATUS[run.status].label }) : EMPLOYMENT[e.status].label}>
                    <StatusDot tone={run ? "accent" : EMPLOYMENT[e.status].tone} label={`, ${run ? tt("org.runStatus", { status: AGENT_STATUS[run.status].label }) : EMPLOYMENT[e.status].label}`} />
                  </span>
                </button>
                {node.reports.length > 0 && (
                  <button type="button" className="org-node-toggle" aria-expanded={!isCollapsed} aria-label={isCollapsed ? tt("org.showUnder", { count: node.span, name: e.name }) : tt("org.hideUnder", { count: node.span, name: e.name })} onClick={() => toggle(e.id)}>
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

// ---- hire ---------------------------------------------------------------------

const ROLE_KINDS: readonly RoleKind[] = ["specialist", "manager", "director", "ceo"];

/** `then`: where to go after hiring, the new person's page (default) or their chat. */
export function HireDialog({ companyId, org, onClose, then = "profile" }: { companyId: string; org: OrgView; onClose: () => void; then?: "profile" | "chat" }) {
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
      toast("success", tt("org.hired", { name: employee.name }), employee.title);
      onClose();
      navigate(then === "chat" ? `/chat/${employee.id}` : `/employees/${employee.id}`);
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
      title={tt("org.hireTitle")}
      description={tt("companyScreens.hireLede")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="hire-employee" busy={hire.isPending}>
            {tt("org.hire")}
          </Button>
        </>
      }
    >
      <form id="hire-employee" className="form" onSubmit={submit}>
        <div className="form-row">
          <Field label={tt("org.name")} error={submitted && !name.trim() ? tt("org.nameRequired") : null}>
            {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
          </Field>
          <Field label={tt("org.jobTitle")} error={submitted && !title.trim() ? tt("org.jobTitleRequired") : null}>
            {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...p} />}
          </Field>
        </div>
        <Field label={tt("org.responsibleFor")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Disclosure title={tt("companyScreens.moreChoices")} summary={tt("companyScreens.moreChoicesHint")}>
          <div className="form-row form-row-3">
            <Field label={tt("org.level")}>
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
            <Field label={tt("org.department")} optional>
              {(p) => (
                <select className="select" value={department} onChange={(e) => setDepartment(e.target.value)} {...p}>
                  <option value="">{tt("tasks.none")}</option>
                  {org.departments.map((d: Department) => (
                    <option key={d.id} value={d.id}>
                      {templateText(d.name)}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label={tt("org.reportsTo")} optional>
              {(p) => (
                <select className="select" value={manager} onChange={(e) => setManager(e.target.value)} {...p}>
                  <option value="">{tt("tasks.nobody")}</option>
                  {active.map((r) => (
                    <option key={r.employee.id} value={r.employee.id}>
                      {r.employee.name} ({r.employee.title})
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
          <Field label={tt("org.skills")} optional hint={tt("tasks.skillsHint")}>
            {(p) => <input className="input" value={skills} onChange={(e) => setSkills(e.target.value)} placeholder={tt("org.skillsPlaceholder")} {...p} />}
          </Field>
        </Disclosure>
        {hire.error && <ErrorState compact error={hire.error} title={tt("org.hireRefused")} />}
      </form>
    </Dialog>
  );
}

// ---- departments ----------------------------------------------------------------

export function DepartmentsPage() {
  const [creating, setCreating] = useState(false);
  return (
    <Page
      title={tt("org.departments")}
      description={tt("org.departmentsDesc")}
      actions={
        <>
          <CompanyPicker />
          <Button variant="primary" icon={Network} onClick={() => setCreating(true)}>
            {tt("org.newDepartment")}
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
  const deptNames = useMemo(() => new Map((org.data?.chart.departments ?? []).map((d) => [d.id, templateText(d.name)])), [org.data]);
  const list = org.data?.chart.departments ?? [];
  return (
    <>
      {org.error && <ErrorState error={org.error} title={tt("org.departmentsLoadFailed")} onRetry={() => void org.refetch()} />}
      {org.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {org.data && list.length === 0 && (
        <div className="panel">
          <EmptyState icon={Network} title={tt("org.noDepartments")} actions={<Button onClick={() => onCreatingChange(true)}>{tt("org.createDepartment")}</Button>}>
            <p>{tt("org.noDepartmentsBody")}</p>
          </EmptyState>
        </div>
      )}
      {list.length > 0 && (
        <section className="panel">
          <div className="table-wrap">
            <table aria-label={tt("org.departments")} className="table">
              <thead>
                <tr>
                  <th scope="col">{tt("org.department")}</th>
                  <th scope="col">{tt("org.partOf")}</th>
                  <th scope="col">{tt("org.head")}</th>
                  <th scope="col" className="col-num">{tt("org.people")}</th>
                </tr>
              </thead>
              <tbody>
                {list.map((d) => (
                  <tr key={d.id}>
                    <td>{templateText(d.name)}</td>
                    <td>{d.parent_id ? (deptNames.get(d.parent_id) ?? tt("tasks.unknown")) : <span className="muted">{tt("org.topLevel")}</span>}</td>
                    <td>{d.head_id ? <Link to={`/employees/${d.head_id}`} className="link-btn">{names.get(d.head_id) ?? tt("tasks.unknown")}</Link> : <span className="muted">{tt("org.noHead")}</span>}</td>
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
      toast("success", tt("org.departmentCreated", { name: d.name }));
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("org.newDepartment")}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="new-department" busy={create.isPending} why={!name.trim() && tt("whyOff.missing")}>
            {tt("org.create")}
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
        <Field label={tt("org.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}</Field>
        <Field label={tt("org.partOf")} optional>
          {(p) => (
            <select className="select" value={parent} onChange={(e) => setParent(e.target.value)} {...p}>
              <option value="">{tt("org.topLevel")}</option>
              {departments.map((d) => (
                <option key={d.id} value={d.id}>
                  {templateText(d.name)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={tt("tasks.fieldDescription")} optional>
          {(p) => <textarea className="textarea" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {create.error && <ErrorState compact error={create.error} title={tt("org.departmentCreateFailed")} />}
      </form>
    </Dialog>
  );
}
