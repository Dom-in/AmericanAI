/** Onboarding steps 2 and 3: a company from a template, then a small, checkable first task. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Button, ErrorState, Field, Skeleton, cx } from "@/components/ui";
import { api, type Company, type Task } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { plural, useT } from "@/lib/i18n";
import { parseCriteria, pickFirstEmployee, suggestFirstTask, type OnboardingProgress } from "@/lib/onboarding";
import { useCompanies, useCompanyTemplates, useOrgView } from "@/lib/queries";
import { TemplateIcon } from "@/features/companies/TemplateIcon";
import { useRoving } from "@/lib/roving";
import { rich } from "@/components/RichText";
import { toast } from "@/lib/toast";

// ---- step 2: a company from a template -----------------------------------------------

export function CompanyStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const client = useQueryClient();
  const templates = useCompanyTemplates();
  const [templateId, setTemplateId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const chosenId = templateId ?? templates.data?.[0]?.id ?? null;
  const templateList = templates.data ?? [];
  const templateItem = useRoving({ count: templateList.length, selectedIndex: templateList.findIndex((tpl) => tpl.id === chosenId), onMove: (i) => setTemplateId(templateList[i]?.id ?? null) });

  const create = useMutation({
    mutationFn: () => api.companyCreateFromTemplate(chosenId as string, { name: name.trim() || null }),
    onSuccess: (made) => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", t("onboarding.company.created", { name: made.company.name }), plural("onboarding.company.hired", made.employees.length));
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (chosenId) create.mutate();
  };

  if (p.company.done) {
    const name = <strong>{p.company.name}</strong>;
    const org = <Link to="/employees">{t("onboarding.company.org")}</Link>;
    const companies = <Link to="/companies">{t("onboarding.company.companies")}</Link>;
    return (
      <div className="stack">
        <p className="onboard-note">{rich(t("onboarding.company.exists"), { name, org, companies })}</p>
      </div>
    );
  }

  return (
    <form className="stack" onSubmit={submit}>
      <p className="muted">{t("onboarding.company.intro")}</p>
      {templates.isPending && <Skeleton lines={3} />}
      {templates.error && <ErrorState compact error={templates.error} onRetry={() => void templates.refetch()} />}
      <div className="onboard-templates" role="radiogroup" aria-label={t("onboarding.company.template")}>
        {templateList.map((tpl, i) => (
          <button key={tpl.id} {...templateItem(i)} type="button" role="radio" aria-checked={tpl.id === chosenId} className={cx("template-option", tpl.id === chosenId && "is-selected")} onClick={() => setTemplateId(tpl.id)}>
            <span className="template-option-name">
              <TemplateIcon icon={tpl.icon} />
              <strong>{tpl.name}</strong>
            </span>
            <small>
              {plural("onboarding.company.nEmployees", tpl.headcount)} · {plural("onboarding.company.nDepartments", tpl.departments.length)}
            </small>
            <span className="muted">{tpl.description}</span>
          </button>
        ))}
      </div>
      <Field label={t("onboarding.company.name")} optional hint={t("onboarding.company.nameHint")}>
        {(f) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...f} />}
      </Field>
      {create.error && <ErrorState compact error={create.error} title={t("onboarding.company.failed")} />}
      <div className="onboard-actions">
        <Button type="submit" variant="primary" busy={create.isPending} why={!chosenId && t("whyOff.choose")}>
          {t("onboarding.company.create")}
        </Button>
        <Link to="/companies?new=1" className="link-btn">
          {t("onboarding.company.blank")}
        </Link>
      </div>
    </form>
  );
}

// ---- step 3: a small, checkable first task ----------------------------------------------

export function TaskStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const companies = useCompanies();
  const list = companies.data ?? [];
  const [companyId, setCompanyId] = useState<string | null>(null);
  const company = list.find((c) => c.id === companyId) ?? list.find((c) => c.id === p.company.id) ?? list[0] ?? null;

  if (p.task.done)
    return (
      <p className="onboard-note">
        {rich(t("onboarding.task.assigned", { criteria: plural("onboarding.task.nCriteria", p.task.criteria) }), { task: <Link to={`/tasks/${p.task.id}`}>{p.task.title}</Link> })}
      </p>
    );
  if (!company)
    return (
      <p className="muted">{t("onboarding.task.needCompany")}</p>
    );
  return (
    <div className="stack">
      {list.length > 1 && (
        <Field label={t("onboarding.task.company")}>
          {(f) => (
            <select className="select" value={company.id} onChange={(e) => setCompanyId(e.target.value)} {...f}>
              {list.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {!p.ai.done && <p className="onboard-note tone-warn">{t("onboarding.task.noModel")}</p>}
      <FirstTaskForm key={company.id} company={company} />
    </div>
  );
}

function FirstTaskForm({ company }: { company: Company }) {
  const t = useT();
  const client = useQueryClient();
  const org = useOrgView(company.id, false);
  const suggestion = useMemo(() => suggestFirstTask(company), [company]);
  const [title, setTitle] = useState(suggestion.title);
  const [description, setDescription] = useState(suggestion.description);
  const [criteria, setCriteria] = useState(suggestion.criteria.join("\n"));
  const [employeeId, setEmployeeId] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState(false);

  const employees = (org.data?.employees ?? []).map((r) => r.employee).filter((e) => e.status !== "retired");
  const fallback = pickFirstEmployee(employees);
  const assignee = employees.find((e) => e.id === employeeId) ?? fallback;
  const cleanCriteria = parseCriteria(criteria);

  const create = useMutation({
    mutationFn: async (start: boolean): Promise<Task> => {
      if (!assignee) throw new Error(t("onboarding.task.chooseWho"));
      const task = await api.taskCreate({ company: company.id, assignee: assignee.id, title: title.trim(), description: description.trim(), category: "documentation", spec: { acceptance_criteria: cleanCriteria } });
      if (start) await startWork(task);
      return task;
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      void client.invalidateQueries({ queryKey: queryKeys.work });
    },
    onSuccess: (task, start) =>
      toast("success", t("onboarding.task.created"), start ? t("onboarding.task.started", { name: assignee?.name ?? t("onboarding.task.theEmployee"), title: task.title }) : t("onboarding.task.waiting", { title: task.title })),
  });

  const titleError = submitted && !title.trim() ? t("onboarding.task.titleError") : null;
  const criteriaError = submitted && cleanCriteria.length === 0 ? t("onboarding.task.criteriaError") : null;
  const submit = (start: boolean) => (e?: FormEvent) => {
    e?.preventDefault();
    setSubmitted(true);
    if (!title.trim() || cleanCriteria.length === 0 || !assignee) return;
    create.mutate(start);
  };

  if (org.isPending) return <Skeleton lines={4} />;
  if (org.error) return <ErrorState compact error={org.error} onRetry={() => void org.refetch()} />;
  if (employees.length === 0)
    return (
      <p className="muted">{rich(t("onboarding.task.noEmployees", { name: company.name }), { org: <Link to="/employees">{t("onboarding.company.org")}</Link> })}</p>
    );

  return (
    <form className="stack" onSubmit={submit(true)}>
      <p className="muted">{t("onboarding.task.startSmall")}</p>
      <Field label={t("onboarding.task.who")} hint={t("onboarding.task.whoHint")}>
        {(f) => (
          <select className="select" value={assignee?.id ?? ""} onChange={(e) => setEmployeeId(e.target.value)} {...f}>
            {employees.map((e) => (
              <option key={e.id} value={e.id}>
                {e.name}, {e.title}
              </option>
            ))}
          </select>
        )}
      </Field>
      <Field label={t("onboarding.task.task")} error={titleError}>
        {(f) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...f} />}
      </Field>
      <Field label={t("onboarding.task.whatToDo")} optional>
        {(f) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...f} />}
      </Field>
      <Field label={t("onboarding.task.criteria")} hint={t("onboarding.task.criteriaHint")} error={criteriaError}>
        {(f) => <textarea className="textarea" rows={4} value={criteria} onChange={(e) => setCriteria(e.target.value)} {...f} />}
      </Field>
      {create.error && <ErrorState compact error={create.error} title={t("onboarding.task.failed")} />}
      <div className="onboard-actions">
        <Button type="submit" variant="primary" icon={Play} busy={create.isPending && create.variables === true}>
          {t("onboarding.task.createStart")}
        </Button>
        <Button onClick={() => submit(false)()} busy={create.isPending && create.variables === false}>
          {t("onboarding.task.createOnly")}
        </Button>
      </div>
    </form>
  );
}

/** The same start rule as the task page: an assigned backlog task is assigned and started in one call. */
export function startWork(task: Pick<Task, "id" | "assignee" | "status">) {
  return task.assignee && (task.status === "backlog" || task.status === "planned") ? api.workAssignAndStart(task.id, task.assignee) : api.workStart(task.id);
}
