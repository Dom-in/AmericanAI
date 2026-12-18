/**
 * Getting started: four steps from an empty install to a reviewed first task.
 * Each step is marked done from backend data (see `lib/onboarding.ts`); the
 * buttons here only start the work, they never tick a step themselves.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ChevronDown, Cpu, KeyRound, Play, Radar, Sparkles } from "lucide-react";
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { MOCK_ACCOUNT_NAME, useAppActions } from "@/app/actions";
import { Button, ErrorState, Field, Page, Skeleton, Status, cx, type Tone } from "@/components/ui";
import { AccountDialog } from "@/features/accounts/AccountDialog";
import { api, toAppError, type Company, type ProviderAccount, type ProviderDescriptor, type Task } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { localizeTable, plural, useT } from "@/lib/i18n";
import { ONBOARDING_STEPS, parseCriteria, pickFirstEmployee, setOnboardingDismissed, suggestFirstTask, type OnboardingProgress, type ReviewPhase, type StepId } from "@/lib/onboarding";
import { useAccounts, useCatalog, useCompanies, useCompanyTemplates, useLocalProbes, useOrgView } from "@/lib/queries";
import { useRoving } from "@/lib/roving";
import { richText } from "@/features/provider-dashboard/rich";
import { toast } from "@/lib/toast";
import { useOnboarding } from "./useOnboarding";
import "./onboarding.css";

export function OnboardingPage() {
  const t = useT();
  const navigate = useNavigate();
  const { progress, error, retry } = useOnboarding();
  // `null` follows the current step; "none" means the owner folded every step away.
  const [open, setOpen] = useState<StepId | "none" | null>(null);
  const shown = open === "none" ? null : (open ?? progress?.current ?? null);
  const position = progress?.current ? ONBOARDING_STEPS.findIndex((s) => s.id === progress.current) + 1 : null;

  const skip = () => {
    setOnboardingDismissed(true);
    navigate("/");
  };

  // Seeing the guide means the owner wants it: clear an earlier "skip".
  useEffect(() => setOnboardingDismissed(false), []);

  return (
    <Page
      title={t("onboarding.gettingStarted")}
      description={t("onboarding.page.description")}
      actions={
        <Button variant="ghost" onClick={skip}>
          {progress?.complete ? t("onboarding.page.close") : t("onboarding.page.skip")}
        </Button>
      }
    >
      <div className="onboard">
        {error && <ErrorState error={error} title={t("onboarding.page.unreadable")} onRetry={retry} />}
        {!progress && !error && <Skeleton lines={6} />}
        {progress && (
          <>
            <p className="onboard-count" aria-live="polite">
              {position ? t("onboarding.page.position", { position, total: ONBOARDING_STEPS.length }) : t("onboarding.page.allFour")}
              <span className="faint"> · {plural("onboarding.page.nDone", progress.doneCount)}</span>
            </p>
            <ol className="onboard-steps">
              {progress.steps.map((step, i) => (
                <li key={step.id} className={cx("onboard-step", `is-${step.state}`, shown === step.id && "is-open")}>
                  <button type="button" className="onboard-step-head" aria-expanded={shown === step.id} onClick={() => setOpen(shown === step.id ? "none" : step.id)}>
                    <span className="onboard-mark" aria-hidden>
                      {step.state === "done" ? <Check size={14} /> : i + 1}
                    </span>
                    <span className="onboard-step-label">{t(`onboarding.step.${step.id}.label`)}</span>
                    <StepSummary id={step.id} progress={progress} />
                    <ChevronDown size={15} aria-hidden className="onboard-chevron" />
                  </button>
                  {shown === step.id && (
                    <div className="onboard-step-body">
                      {step.id === "ai" && <AiStep progress={progress} />}
                      {step.id === "company" && <CompanyStep progress={progress} />}
                      {step.id === "task" && <TaskStep progress={progress} />}
                      {step.id === "review" && <ReviewStep progress={progress} />}
                    </div>
                  )}
                </li>
              ))}
            </ol>
            {progress.complete && (
              <div className="onboard-finish">
                <h2>{t("onboarding.finish.title")}</h2>
                <p className="muted">{t("onboarding.finish.text")}</p>
                <div className="onboard-actions">
                  {progress.task.id && (
                    <Link className="btn btn-primary" to={`/tasks/${progress.task.id}`}>
                      <span>{t("onboarding.finish.evidence")}</span>
                    </Link>
                  )}
                  <Link className="btn btn-secondary" to="/activity">
                    <span>{t("onboarding.finish.activity")}</span>
                  </Link>
                  <Link className="btn btn-secondary" to="/tasks">
                    <span>{t("onboarding.finish.next")}</span>
                  </Link>
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </Page>
  );
}

function StepSummary({ id, progress: p }: { id: StepId; progress: OnboardingProgress }) {
  const t = useT();
  let text: string | null = null;
  let tone: Tone = "ok";
  if (id === "ai" && p.ai.done) {
    text = p.ai.mockOnly ? t("onboarding.summary.mockOnly") : plural("onboarding.summary.ready", p.ai.usableModels);
    tone = p.ai.mockOnly ? "warn" : "ok";
  } else if (id === "ai" && p.ai.accountsWithoutModels) {
    text = t("onboarding.summary.noModel");
    tone = "warn";
  } else if (id === "company" && p.company.done) text = p.company.name;
  else if (id === "task" && p.task.done) text = plural("onboarding.summary.criteria", p.task.criteria);
  else if (id === "review" && p.task.done) {
    const phase = PHASES[p.review.phase];
    text = phase.label;
    tone = phase.tone;
  }
  if (!text) return null;
  return (
    <span className="onboard-step-summary">
      <Status tone={tone}>{text}</Status>
    </span>
  );
}

// ---- step 1: an AI account or a local model ----------------------------------------

function AiStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const client = useQueryClient();
  const actions = useAppActions();
  const catalog = useCatalog();
  const accounts = useAccounts();
  const probes = useLocalProbes();
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);

  const servers = useMemo(() => (catalog.data ?? []).filter((d) => d.local && d.protocol !== "mock"), [catalog.data]);
  const reachable = (probes.data ?? []).filter((probe) => probe.reachable && servers.some((d) => d.kind === probe.provider));
  const hasMock = (accounts.data ?? []).some((a) => a.provider === "mock");

  const discover = async (account: ProviderAccount, name: string) => {
    try {
      const report = await api.modelsDiscover(account.id);
      toast("success", t("onboarding.ai.connected", { name }), plural("onboarding.ai.listed", report.models_found));
    } catch (e) {
      const err = toAppError(e);
      toast("error", t("onboarding.ai.listFailed", { name }), `${failureCopy(err.providerKind).title}: ${err.message}`);
    }
  };

  const connectLocal = async (d: ProviderDescriptor) => {
    setBusy(d.kind);
    try {
      await discover(await api.accountAdd({ provider: d.kind, display_name: d.name }), d.name);
    } catch (e) {
      toast("error", t("onboarding.ai.couldNotAdd", { name: d.name }), toAppError(e).message);
    } finally {
      setBusy(null);
    }
  };

  const addMock = async () => {
    setBusy("mock");
    try {
      await actions.addMockAccount();
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="stack">
      {p.ai.done && (
        <p className={p.ai.mockOnly ? "onboard-note tone-warn" : "onboard-note"}>
          {p.ai.mockOnly
            ? t("onboarding.ai.mockOnly", { name: MOCK_ACCOUNT_NAME })
            : t("onboarding.ai.ready", {
                models: plural("onboarding.nModels", p.ai.usableModels),
                kinds: [p.ai.localModels > 0 && plural("onboarding.ai.nLocal", p.ai.localModels), p.ai.cloudModels > 0 && plural("onboarding.ai.nCloud", p.ai.cloudModels)].filter(Boolean).join(", "),
              })}
        </p>
      )}
      {p.ai.accountsWithoutModels && (
        <p className="onboard-note tone-warn">
          {richText(t("onboarding.ai.noModels"), { accounts: <Link to="/accounts">{t("onboarding.ai.accountsLink")}</Link> })}
        </p>
      )}

      <section className="onboard-option" aria-labelledby="onboard-local">
        <header>
          <Cpu size={16} aria-hidden />
          <h3 id="onboard-local">{t("onboarding.local.title")}</h3>
          <span className="faint">{t("onboarding.local.sub")}</span>
        </header>
        {probes.isFetching ? (
          <p className="muted">{t("onboarding.local.looking")}</p>
        ) : probes.error ? (
          <ErrorState compact error={probes.error} title={t("onboarding.local.detectFailed")} />
        ) : reachable.length === 0 ? (
          <p className="muted">{t("onboarding.local.none", { servers: servers.map((d) => d.name).join(", ") || t("onboarding.local.aServer") })}</p>
        ) : (
          <ul className="onboard-list">
            {reachable.map((probe) => {
              const d = servers.find((s) => s.kind === probe.provider);
              if (!d) return null;
              const connected = probe.existing_account_ids.length > 0;
              return (
                <li key={probe.provider}>
                  <div className="cell-stack">
                    <span>{probe.provider_name}</span>
                    <small className="truncate" title={probe.models.join(", ")}>
                      {richText(t("onboarding.local.answering", { models: plural("onboarding.nModels", probe.models.length) }), { url: <span className="mono">{probe.base_url}</span> })}
                    </small>
                  </div>
                  {connected ? (
                    <Status tone="ok">{t("onboarding.local.connected")}</Status>
                  ) : (
                    <Button size="sm" variant="primary" onClick={() => void connectLocal(d)} busy={busy === d.kind}>
                      {t("onboarding.local.connect")}
                    </Button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
        <div className="onboard-actions">
          <Button size="sm" icon={Radar} onClick={() => void client.invalidateQueries({ queryKey: queryKeys.localProbes })} busy={probes.isFetching}>
            {t("onboarding.local.detectAgain")}
          </Button>
          <Link to="/local" className="link-btn">
            {t("onboarding.local.settings")}
          </Link>
        </div>
      </section>

      <section className="onboard-option" aria-labelledby="onboard-cloud">
        <header>
          <KeyRound size={16} aria-hidden />
          <h3 id="onboard-cloud">{t("onboarding.cloud.title")}</h3>
          <span className="faint">{t("onboarding.cloud.sub")}</span>
        </header>
        <p className="muted">{t("onboarding.cloud.text")}</p>
        <div className="onboard-actions">
          <Button size="sm" variant={reachable.length === 0 ? "primary" : "secondary"} icon={KeyRound} onClick={() => setAdding(true)} disabled={!catalog.data}>
            {t("onboarding.cloud.add")}
          </Button>
        </div>
      </section>

      {!hasMock && (
        <section className="onboard-option" aria-labelledby="onboard-mock">
          <header>
            <Sparkles size={16} aria-hidden />
            <h3 id="onboard-mock">{t("onboarding.mock.title")}</h3>
            <span className="faint">{t("onboarding.mock.sub")}</span>
          </header>
          <p className="muted">{t("onboarding.mock.text")}</p>
          <div className="onboard-actions">
            <Button size="sm" onClick={() => void addMock()} busy={busy === "mock"}>
              {t("onboarding.mock.use")}
            </Button>
          </div>
        </section>
      )}

      {adding && catalog.data && <AccountDialog catalog={catalog.data} account={null} models={[]} onClose={() => setAdding(false)} onAdded={(account) => void discover(account, account.display_name)} />}
    </div>
  );
}

// ---- step 2: a company from a template -----------------------------------------------

function CompanyStep({ progress: p }: { progress: OnboardingProgress }) {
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
        <p className="onboard-note">{richText(t("onboarding.company.exists"), { name, org, companies })}</p>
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
            <strong>{tpl.name}</strong>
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
        <Button type="submit" variant="primary" busy={create.isPending} disabled={!chosenId}>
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

function TaskStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const companies = useCompanies();
  const list = companies.data ?? [];
  const [companyId, setCompanyId] = useState<string | null>(null);
  const company = list.find((c) => c.id === companyId) ?? list.find((c) => c.id === p.company.id) ?? list[0] ?? null;

  if (p.task.done)
    return (
      <p className="onboard-note">
        {richText(t("onboarding.task.assigned", { criteria: plural("onboarding.task.nCriteria", p.task.criteria) }), { task: <Link to={`/tasks/${p.task.id}`}>{p.task.title}</Link> })}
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
            <select className="input" value={company.id} onChange={(e) => setCompanyId(e.target.value)} {...f}>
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
      <p className="muted">{richText(t("onboarding.task.noEmployees", { name: company.name }), { org: <Link to="/employees">{t("onboarding.company.org")}</Link> })}</p>
    );

  return (
    <form className="stack" onSubmit={submit(true)}>
      <p className="muted">{t("onboarding.task.startSmall")}</p>
      <Field label={t("onboarding.task.who")} hint={t("onboarding.task.whoHint")}>
        {(f) => (
          <select className="input" value={assignee?.id ?? ""} onChange={(e) => setEmployeeId(e.target.value)} {...f}>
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
function startWork(task: Pick<Task, "id" | "assignee" | "status">) {
  return task.assignee && (task.status === "backlog" || task.status === "planned") ? api.workAssignAndStart(task.id, task.assignee) : api.workStart(task.id);
}

// ---- step 4: watch it run, then review ----------------------------------------------------

const PHASES: Record<ReviewPhase, { label: string; tone: Tone; text: string }> = localizeTable({
  no_task: { label: "No task yet", tone: "neutral", text: "Give an employee a task in step 3 first." },
  not_started: { label: "Not started", tone: "neutral", text: "The task is assigned but nobody has started on it." },
  running: { label: "Working", tone: "accent", text: "The employee is working. The run shows each step, the model it used and what it cost as it happens." },
  needs_you: { label: "Needs you", tone: "warn", text: "The work is paused: it is waiting for an approval, or it is blocked. Open Reviews to allow or deny what the employee asked for." },
  waiting_review: { label: "Ready for review", tone: "warn", text: "The employee says it is done. Read the result, check it against each acceptance criterion, then complete it or send it back with feedback." },
  reviewed: { label: "Reviewed", tone: "ok", text: "You reviewed the result and the task is complete. The evidence and the full activity trail stay on the task." },
  failed: { label: "Failed", tone: "danger", text: "The attempt failed. The task shows why; fix the cause (often the model or account) and start it again." },
}, "onboarding.phase", ["label", "text"]);

function ReviewStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const client = useQueryClient();
  const phase = PHASES[p.review.phase];
  const start = useMutation({
    mutationFn: async () => {
      if (!p.task.id) throw new Error(t("onboarding.review.noTask"));
      const view = await api.taskGet(p.task.id);
      return startWork(view.detail.task);
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      void client.invalidateQueries({ queryKey: queryKeys.work });
    },
  });

  return (
    <div className="stack">
      <p className="onboard-note">
        <Status tone={phase.tone}>{phase.label}</Status> {phase.text}
      </p>
      {start.error && <ErrorState compact error={start.error} title={t("onboarding.review.startFailed")} />}
      {p.task.id && (
        <div className="onboard-actions">
          {(p.review.phase === "not_started" || p.review.phase === "failed") && (
            <Button variant="primary" icon={Play} onClick={() => start.mutate()} busy={start.isPending}>
              {p.review.phase === "failed" ? t("onboarding.review.tryAgain") : t("onboarding.review.start")}
            </Button>
          )}
          {p.review.phase === "waiting_review" || p.review.phase === "needs_you" ? (
            <Link className="btn btn-primary" to="/reviews">
              <span>{t("onboarding.review.openReviews")}</span>
            </Link>
          ) : null}
          <Link className="btn btn-secondary" to={`/tasks/${p.task.id}`}>
            <span>{t("onboarding.review.openTask")}</span>
          </Link>
          {p.review.runId && (
            <Link className="btn btn-secondary" to={`/agents/${p.review.runId}`}>
              <span>{t("onboarding.review.watchRun")}</span>
            </Link>
          )}
          <Link to="/activity" className="link-btn">
            {t("onboarding.review.activity")}
          </Link>
        </div>
      )}
    </div>
  );
}

