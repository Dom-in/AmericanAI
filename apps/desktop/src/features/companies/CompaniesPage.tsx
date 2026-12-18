import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Building2, ListChecks, Pencil, Plus, ShieldCheck, Users } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { Link, useSearchParams } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Avatar, RunRow, TaskStatusMark } from "@/components/work";
import { Button, EmptyState, ErrorState, Field, Metric, Page, Panel, Segmented, Skeleton, cx } from "@/components/ui";
import { api, type Company, type CompanyTemplate, type DepartmentTemplate, type RoleTemplate, type TaskBrief } from "@/lib/api";
import { useCurrentCompany } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { formatInt, formatUsd, plural } from "@/lib/format";
import { parseOptionalNumber } from "@/lib/models";
import { useBriefing, useCompanyOverview, useCompanyTemplate, useCompanyTemplates } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { ROLE_LABEL } from "@/lib/work";

export function CompaniesPage() {
  const { companies, list, company, select } = useCurrentCompany();
  const briefing = useBriefing();
  const [params, setParams] = useSearchParams();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Company | null>(null);

  useEffect(() => {
    if (params.get("new") === "1") {
      setCreating(true);
      setParams({}, { replace: true });
    }
  }, [params, setParams]);

  const briefOf = (id: string) => briefing.data?.companies.find((c) => c.id === id);

  return (
    <Page
      title="Companies"
      description="Each company has its own people, tasks and approval policy. Pick one to see how it is doing."
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
          New company
        </Button>
      }
    >
      {companies.error && <ErrorState error={companies.error} title="Companies could not be loaded" onRetry={() => void companies.refetch()} />}
      {companies.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {companies.data && list.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={Building2}
            title="No companies yet"
            actions={
              <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
                Create a company
              </Button>
            }
          >
            <p>A company is where AI employees are hired and given work. Start from a template to get a staffed organisation in one step, or start blank and hire people yourself.</p>
          </EmptyState>
        </div>
      )}

      {list.length > 0 && (
        <div className="company-layout">
          <ul className="company-list" aria-label="Companies">
            {list.map((c) => {
              const brief = briefOf(c.id);
              return (
                <li key={c.id}>
                  <button type="button" className={cx("company-card", company?.id === c.id && "is-selected")} aria-pressed={company?.id === c.id} onClick={() => select(c.id)}>
                    <Avatar name={c.name} square />
                    <span className="company-card-text">
                      <strong className="truncate">{c.name}</strong>
                      <small className="truncate">{brief ? `${plural(brief.headcount, "employee")} · ${plural(brief.open_tasks, "open task")}` : "…"}</small>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
          {company && <CompanyOverviewPanel company={company} onEdit={() => setEditing(company)} />}
        </div>
      )}

      {creating && (
        <CreateCompanyDialog
          onClose={() => setCreating(false)}
          onCreated={(c) => {
            select(c.id);
            setCreating(false);
          }}
        />
      )}
      {editing && <EditCompanyDialog company={editing} onClose={() => setEditing(null)} />}
    </Page>
  );
}

function CompanyOverviewPanel({ company, onEdit }: { company: Company; onEdit: () => void }) {
  const overview = useCompanyOverview(company.id);
  const client = useQueryClient();
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", "The run could not be stopped", e.message),
  });
  const o = overview.data;
  const counts = o?.task_stats.counts;

  return (
    <div className="company-overview">
      <section className="panel">
        <header className="panel-head">
          <h2>{company.name}</h2>
          <div className="panel-actions">
            <Button size="sm" icon={Pencil} onClick={onEdit}>
              Edit
            </Button>
          </div>
        </header>
        <div className="panel-body">
          <dl className="dl">
            <dt>Mission</dt>
            <dd className="selectable">{company.mission || <span className="muted">Not set</span>}</dd>
            {company.description && (
              <>
                <dt>Description</dt>
                <dd className="selectable">{company.description}</dd>
              </>
            )}
            <dt>Monthly budget</dt>
            <dd>{company.monthly_budget_usd != null ? formatUsd(company.monthly_budget_usd) : <span className="muted">No budget set</span>}</dd>
            <dt>Approvals</dt>
            <dd>{APPROVAL_POLICY_TEXT[company.policy.approval_policy]}</dd>
          </dl>
        </div>
      </section>

      {overview.error && <ErrorState error={overview.error} title="The overview could not be loaded" onRetry={() => void overview.refetch()} />}
      {overview.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {o && counts && (
        <>
          <div className="metric-strip" aria-label="Company at a glance">
            <Metric label="Employees" value={formatInt(o.stats.headcount)} note={`${plural(o.stats.departments, "department")}${o.stats.retired > 0 ? ` · ${o.stats.retired} retired` : ""}`} />
            <Metric label="Working now" value={formatInt(o.working.length)} note={o.waiting_runs.length > 0 ? `${o.waiting_runs.length} held up` : "runs in motion"} tone={o.working.length > 0 ? "accent" : undefined} />
            <Metric
              label="Open tasks"
              value={formatInt(counts.remaining)}
              note={[`${counts.completed} completed`, counts.blocked > 0 && `${counts.blocked} blocked`, counts.overdue > 0 && `${counts.overdue} overdue`].filter(Boolean).join(" · ")}
            />
            <Metric
              label="Waiting for you"
              value={formatInt(o.pending_approvals + o.reviewing_tasks.length)}
              note={`${plural(o.pending_approvals, "approval")} · ${plural(o.reviewing_tasks.length, "review")}`}
              tone={o.pending_approvals + o.reviewing_tasks.length > 0 ? "warn" : undefined}
            />
          </div>

          <div className="quick-links">
            <Link to="/employees" className="btn btn-secondary">
              <Users size={14} aria-hidden />
              <span>Organisation</span>
            </Link>
            <Link to="/tasks" className="btn btn-secondary">
              <ListChecks size={14} aria-hidden />
              <span>Tasks</span>
            </Link>
            <Link to="/board" className="btn btn-secondary">
              <span>Task board</span>
            </Link>
            {o.pending_approvals + o.reviewing_tasks.length > 0 && (
              <Link to="/reviews" className="btn btn-secondary">
                <ShieldCheck size={14} aria-hidden />
                <span>Reviews and approvals</span>
              </Link>
            )}
          </div>

          <Panel title="Working now" flush>
            {o.working.length + o.waiting_runs.length === 0 ? (
              <EmptyState compact title="Nobody is working">
                <p>Open a task and choose Start work to put its assignee on it.</p>
              </EmptyState>
            ) : (
              <ul className="run-list">
                {[...o.working, ...o.waiting_runs].map((r) => (
                  <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
                ))}
              </ul>
            )}
          </Panel>

          {(o.blocked_tasks.length > 0 || o.reviewing_tasks.length > 0) && (
            <Panel title="Needs attention" flush>
              <ul className="link-list">
                {[...o.reviewing_tasks, ...o.blocked_tasks].map((t) => (
                  <TaskBriefRow key={t.id} task={t} />
                ))}
              </ul>
            </Panel>
          )}
        </>
      )}
    </div>
  );
}

export function TaskBriefRow({ task, showCompany }: { task: TaskBrief; showCompany?: boolean }) {
  return (
    <li>
      <Link to={task.status === "reviewing" ? "/reviews" : `/tasks/${task.id}`} className="link-row">
        <span className="truncate">{task.title}</span>
        <span className="link-row-end">
          {task.status_reason && <span className="muted truncate">{task.status_reason.message}</span>}
          <span className="faint">
            {[showCompany && task.company_name, task.assignee_name ?? "Unassigned"].filter(Boolean).join(" · ")}
          </span>
          <TaskStatusMark status={task.status} />
        </span>
      </Link>
    </li>
  );
}

const APPROVAL_POLICY_TEXT = {
  always_ask: "Every action that changes something asks you first",
  ask_for_high_risk: "High-risk actions ask you first",
  allow_within_limits: "Actions within each employee's authority run without asking",
} as const;

// ---- create -------------------------------------------------------------------

function CreateCompanyDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (company: Company) => void }) {
  const templates = useCompanyTemplates();
  const client = useQueryClient();
  const [mode, setMode] = useState<"template" | "blank">("template");
  const [templateId, setTemplateId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [mission, setMission] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const chosenId = templateId ?? templates.data?.[0]?.id ?? null;
  const template = useCompanyTemplate(mode === "template" ? chosenId : null);

  const create = useMutation({
    mutationFn: async (): Promise<{ company: Company; hired: number }> => {
      if (mode === "template") {
        if (!chosenId) throw new Error("Choose a template.");
        const made = await api.companyCreateFromTemplate(chosenId, { name: name.trim() || null, mission: mission.trim() || null });
        return { company: made.company, hired: made.employees.length };
      }
      return { company: await api.companyCreate({ name: name.trim(), mission: mission.trim() }), hired: 0 };
    },
    onSuccess: ({ company, hired }) => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      toast("success", `"${company.name}" created`, hired > 0 ? `${plural(hired, "employee")} hired from the template.` : "It has no employees yet. Hire the first one in Organisation.");
      onCreated(company);
    },
  });

  const nameError = submitted && mode === "blank" && !name.trim() ? "Give the company a name." : null;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (mode === "blank" && !name.trim()) return;
    create.mutate();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="New company"
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="create-company" busy={create.isPending} disabled={mode === "template" && !chosenId}>
            Create company
          </Button>
        </>
      }
    >
      <form id="create-company" className="form" onSubmit={submit}>
        <Segmented
          label="How to start"
          value={mode}
          onChange={setMode}
          options={[
            { value: "template", label: "From a template" },
            { value: "blank", label: "Blank" },
          ]}
        />

        {mode === "template" && (
          <div className="template-picker">
            <div className="template-list" role="radiogroup" aria-label="Template">
              {templates.isPending && <Skeleton lines={3} />}
              {templates.error && <ErrorState compact error={templates.error} onRetry={() => void templates.refetch()} />}
              {(templates.data ?? []).map((t) => (
                <button key={t.id} type="button" role="radio" aria-checked={t.id === chosenId} className={cx("template-option", t.id === chosenId && "is-selected")} onClick={() => setTemplateId(t.id)}>
                  <strong>{t.name}</strong>
                  <small>
                    {plural(t.headcount, "employee")} · {plural(t.departments.length, "department")}
                  </small>
                  <span className="muted">{t.description}</span>
                </button>
              ))}
            </div>
            <div className="template-roster" aria-label="Who will be hired">
              {template.isPending && chosenId && <Skeleton lines={5} />}
              {template.error && <ErrorState compact error={template.error} onRetry={() => void template.refetch()} />}
              {template.data && <TemplateRoster template={template.data} />}
            </div>
          </div>
        )}

        <div className="form-row">
          <Field label="Company name" optional={mode === "template"} error={nameError} hint={mode === "template" ? "Leave empty to use the template's name." : undefined}>
            {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
          </Field>
          <Field label="Mission" optional hint={mode === "template" ? "Leave empty to use the template's mission." : "What the company is for. Employees see it as context."}>
            {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
          </Field>
        </div>
        {create.error && <ErrorState compact error={create.error} title="The company could not be created" />}
      </form>
    </Dialog>
  );
}

function RoleLine({ role, lead }: { role: RoleTemplate; lead?: boolean }) {
  return (
    <li className="roster-role">
      <span className={cx(lead && "roster-lead")}>{role.title}</span>
      <span className="faint">
        {ROLE_LABEL[role.role_kind]}
        {role.skills.length > 0 ? ` · ${role.skills.slice(0, 3).map((s) => s.name).join(", ")}` : ""}
      </span>
    </li>
  );
}

function RosterDepartment({ department }: { department: DepartmentTemplate }) {
  return (
    <li>
      <div className="roster-dept">{department.name}</div>
      <ul className="roster-roles">
        <RoleLine role={department.head} lead />
        {department.members.map((m, i) => (
          <RoleLine key={`${m.title}-${i}`} role={m} />
        ))}
      </ul>
      {(department.sub_departments ?? []).length > 0 && (
        <ul className="roster-sub">
          {(department.sub_departments ?? []).map((d) => (
            <RosterDepartment key={d.name} department={d} />
          ))}
        </ul>
      )}
    </li>
  );
}

/** The template's real roster: exactly the roles that will be hired. */
function TemplateRoster({ template }: { template: CompanyTemplate }) {
  return (
    <>
      <p className="muted selectable">{template.mission}</p>
      <ul className="roster">
        <li>
          <div className="roster-dept">Leadership</div>
          <ul className="roster-roles">
            <RoleLine role={template.ceo} lead />
          </ul>
        </li>
        {template.departments.map((d) => (
          <RosterDepartment key={d.name} department={d} />
        ))}
      </ul>
    </>
  );
}

function EditCompanyDialog({ company, onClose }: { company: Company; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(company.name);
  const [mission, setMission] = useState(company.mission);
  const [description, setDescription] = useState(company.description);
  const [budget, setBudget] = useState(company.monthly_budget_usd != null ? String(company.monthly_budget_usd) : "");
  const parsedBudget = parseOptionalNumber(budget);
  const save = useMutation({
    mutationFn: () => api.companyUpdate(company.id, { name: name.trim(), mission: mission.trim(), description: description.trim(), monthly_budget_usd: parsedBudget === "invalid" ? null : parsedBudget }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", "Company updated");
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Edit ${company.name}`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="edit-company" busy={save.isPending} disabled={parsedBudget === "invalid"}>
            Save
          </Button>
        </>
      }
    >
      <form
        id="edit-company"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <Field label="Name">{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        <Field label="Mission" optional>
          {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
        </Field>
        <Field label="Description" optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label="Monthly budget (USD)" optional error={parsedBudget === "invalid" ? "Enter an amount in US dollars, or leave it empty." : null} hint="Recorded on the company. Spending is not capped by it in this build.">
          {(p) => <input className="input" inputMode="decimal" value={budget} onChange={(e) => setBudget(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title="The company could not be saved" />}
      </form>
    </Dialog>
  );
}
