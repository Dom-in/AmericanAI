import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { GuideLink } from "@/features/onboarding/GuideEntry";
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
import { formatInt, formatUsd } from "@/lib/format";
import { parseOptionalNumber } from "@/lib/models";
import { useBriefing, useCompanyOverview, useCompanyTemplate, useCompanyTemplates } from "@/lib/queries";
import { useRoving } from "@/lib/roving";
import { toast } from "@/lib/toast";
import { ROLE_LABEL } from "@/lib/work";
import { t as tt } from "@/lib/i18n";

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
      title={tt("companies.title")}
      description={tt("companies.description")}
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
          {tt("companies.newCompany")}
        </Button>
      }
    >
      {companies.error && <ErrorState error={companies.error} title={tt("companies.loadFailed")} onRetry={() => void companies.refetch()} />}
      {companies.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {companies.data && list.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={Building2}
            title={tt("companies.emptyTitle")}
            actions={
              <>
                <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
                  {tt("companies.createCompany")}
                </Button>
                <GuideLink />
              </>
            }
          >
            <p>{tt("companies.emptyBody")}</p>
          </EmptyState>
        </div>
      )}

      {list.length > 0 && (
        <div className="company-layout">
          <ul className="company-list" aria-label={tt("companies.title")}>
            {list.map((c) => {
              const brief = briefOf(c.id);
              return (
                <li key={c.id}>
                  <button type="button" className={cx("company-card", company?.id === c.id && "is-selected")} aria-current={company?.id === c.id ? "true" : undefined} onClick={() => select(c.id)}>
                    <Avatar name={c.name} square />
                    <span className="company-card-text">
                      <strong className="truncate">{c.name}</strong>
                      <small className="truncate">{brief ? `${tt("org.nEmployees", { count: brief.headcount })} · ${tt("companies.nOpenTasks", { count: brief.open_tasks })}` : "…"}</small>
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
    onError: (e) => toast("error", tt("companies.stopFailed"), e.message),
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
              {tt("common.edit")}
            </Button>
          </div>
        </header>
        <div className="panel-body">
          <dl className="dl">
            <dt>{tt("companies.mission")}</dt>
            <dd className="selectable">{company.mission || <span className="muted">{tt("companies.notSet")}</span>}</dd>
            {company.description && (
              <>
                <dt>{tt("companies.descriptionLabel")}</dt>
                <dd className="selectable">{company.description}</dd>
              </>
            )}
            <dt>{tt("companies.monthlyBudget")}</dt>
            <dd>{company.monthly_budget_usd != null ? formatUsd(company.monthly_budget_usd) : <span className="muted">{tt("companies.noBudget")}</span>}</dd>
            <dt>{tt("companies.approvals")}</dt>
            <dd>{tt(`companies.policy.${company.policy.approval_policy}`)}</dd>
          </dl>
        </div>
      </section>

      {overview.error && <ErrorState error={overview.error} title={tt("companies.overviewFailed")} onRetry={() => void overview.refetch()} />}
      {overview.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {o && counts && (
        <>
          <div className="metric-strip" aria-label={tt("companies.atAGlance")}>
            <Metric label={tt("companies.employees")} value={formatInt(o.stats.headcount)} note={`${tt("companies.nDepartments", { count: o.stats.departments })}${o.stats.retired > 0 ? ` · ${tt("companies.nRetired", { count: o.stats.retired })}` : ""}`} />
            <Metric label={tt("companies.workingNow")} value={formatInt(o.working.length)} note={o.waiting_runs.length > 0 ? tt("companies.nHeldUp", { count: o.waiting_runs.length }) : tt("companies.runsInMotion")} tone={o.working.length > 0 ? "accent" : undefined} />
            <Metric
              label={tt("companies.openTasks")}
              value={formatInt(counts.remaining)}
              note={[tt("companies.nCompleted", { count: counts.completed }), counts.blocked > 0 && tt("companies.nBlocked", { count: counts.blocked }), counts.overdue > 0 && tt("companies.nOverdue", { count: counts.overdue })].filter(Boolean).join(" · ")}
            />
            <Metric
              label={tt("companies.waitingForYou")}
              value={formatInt(o.pending_approvals + o.reviewing_tasks.length)}
              note={`${tt("companies.nApprovals", { count: o.pending_approvals })} · ${tt("companies.nReviews", { count: o.reviewing_tasks.length })}`}
              tone={o.pending_approvals + o.reviewing_tasks.length > 0 ? "warn" : undefined}
            />
          </div>

          <div className="quick-links">
            <Link to="/employees" className="btn btn-secondary">
              <Users size={14} aria-hidden />
              <span>{tt("companies.organisation")}</span>
            </Link>
            <Link to="/tasks" className="btn btn-secondary">
              <ListChecks size={14} aria-hidden />
              <span>{tt("companies.tasks")}</span>
            </Link>
            <Link to="/board" className="btn btn-secondary">
              <span>{tt("companies.taskBoard")}</span>
            </Link>
            {o.pending_approvals + o.reviewing_tasks.length > 0 && (
              <Link to="/reviews" className="btn btn-secondary">
                <ShieldCheck size={14} aria-hidden />
                <span>{tt("companies.reviewsAndApprovals")}</span>
              </Link>
            )}
          </div>

          <Panel title={tt("companies.workingNow")} flush>
            {o.working.length + o.waiting_runs.length === 0 ? (
              <EmptyState compact title={tt("companies.nobodyWorking")}>
                <p>{tt("companies.nobodyWorkingBody")}</p>
              </EmptyState>
            ) : (
              <ul className="run-list">
                {[...o.working, ...o.waiting_runs].map((r) => (
                  <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
                ))}
              </ul>
            )}
          </Panel>

          <ExtensionGrantsPanel companyId={company.id} name={company.name} />

          {(o.blocked_tasks.length > 0 || o.reviewing_tasks.length > 0) && (
            <Panel title={tt("companies.needsAttention")} flush>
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
            {[showCompany && task.company_name, task.assignee_name ?? tt("tasks.unassigned")].filter(Boolean).join(" · ")}
          </span>
          <TaskStatusMark status={task.status} />
        </span>
      </Link>
    </li>
  );
}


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
  const templateList = templates.data ?? [];
  const templateItem = useRoving({ count: templateList.length, selectedIndex: templateList.findIndex((t) => t.id === chosenId), onMove: (i) => setTemplateId(templateList[i]?.id ?? null) });
  const template = useCompanyTemplate(mode === "template" ? chosenId : null);

  const create = useMutation({
    mutationFn: async (): Promise<{ company: Company; hired: number }> => {
      if (mode === "template") {
        if (!chosenId) throw new Error(tt("companies.chooseTemplate"));
        const made = await api.companyCreateFromTemplate(chosenId, { name: name.trim() || null, mission: mission.trim() || null });
        return { company: made.company, hired: made.employees.length };
      }
      return { company: await api.companyCreate({ name: name.trim(), mission: mission.trim() }), hired: 0 };
    },
    onSuccess: ({ company, hired }) => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      toast("success", tt("companies.created", { name: company.name }), hired > 0 ? tt("companies.hiredFromTemplate", { count: hired }) : tt("companies.noEmployeesYet"));
      onCreated(company);
    },
  });

  const nameError = submitted && mode === "blank" && !name.trim() ? tt("companies.nameRequired") : null;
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
      title={tt("companies.newCompany")}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="create-company" busy={create.isPending} disabled={mode === "template" && !chosenId}>
            {tt("companies.createCompanyBtn")}
          </Button>
        </>
      }
    >
      <form id="create-company" className="form" onSubmit={submit}>
        <Segmented
          label={tt("companies.howToStart")}
          value={mode}
          onChange={setMode}
          options={[
            { value: "template", label: tt("companies.fromTemplate") },
            { value: "blank", label: tt("companies.blank") },
          ]}
        />

        {mode === "template" && (
          <div className="template-picker">
            <div className="template-list" role="radiogroup" aria-label={tt("companies.template")}>
              {templates.isPending && <Skeleton lines={3} />}
              {templates.error && <ErrorState compact error={templates.error} onRetry={() => void templates.refetch()} />}
              {templateList.map((t, i) => (
                <button key={t.id} {...templateItem(i)} type="button" role="radio" aria-checked={t.id === chosenId} className={cx("template-option", t.id === chosenId && "is-selected")} onClick={() => setTemplateId(t.id)}>
                  <strong>{t.name}</strong>
                  <small>
                    {tt("org.nEmployees", { count: t.headcount })} · {tt("companies.nDepartments", { count: t.departments.length })}
                  </small>
                  <span className="muted">{t.description}</span>
                </button>
              ))}
            </div>
            <div className="template-roster" aria-label={tt("companies.whoWillBeHired")}>
              {template.isPending && chosenId && <Skeleton lines={5} />}
              {template.error && <ErrorState compact error={template.error} onRetry={() => void template.refetch()} />}
              {template.data && <TemplateRoster template={template.data} />}
            </div>
          </div>
        )}

        <div className="form-row">
          <Field label={tt("companies.companyName")} optional={mode === "template"} error={nameError} hint={mode === "template" ? tt("companies.nameHint") : undefined}>
            {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
          </Field>
          <Field label={tt("companies.mission")} optional hint={mode === "template" ? tt("companies.missionHintTemplate") : tt("companies.missionHint")}>
            {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
          </Field>
        </div>
        {create.error && <ErrorState compact error={create.error} title={tt("companies.createFailed")} />}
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
          <div className="roster-dept">{tt("companies.leadership")}</div>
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
      toast("success", tt("companies.updated"));
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("org.editEmployee", { name: company.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="edit-company" busy={save.isPending} disabled={parsedBudget === "invalid"}>
            {tt("common.save")}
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
        <Field label={tt("companies.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        <Field label={tt("companies.mission")} optional>
          {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
        </Field>
        <Field label={tt("companies.descriptionLabel")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label={tt("companies.budgetLabel")} optional error={parsedBudget === "invalid" ? tt("companies.budgetInvalid") : null} hint={tt("companies.budgetHint")}>
          {(p) => <input className="input" inputMode="decimal" value={budget} onChange={(e) => setBudget(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={tt("companies.saveFailed")} />}
      </form>
    </Dialog>
  );
}
