import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { toolLabel } from "@/features/hire-from-profile/logic";
import type { ModelPick } from "@/lib/api-automation-checks";
import { WEEKDAYS, plainScheduleApi, type PhraseProblem, type ScheduledTaskDraft, type Weekday } from "@/lib/api-plain-schedule";
import { ownTimeZone } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { getLocale, t } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { REPEATS, costLines, emptyWhen, problemText, specFromWhen, weekdayName, whenFromSpec, whenText, runTime, type Repeat, type WhenForm } from "./plain-schedule";
import { checkForm, sourceOf } from "./work-options";
import { CheckFields, ModelField } from "./WorkOptions";
import "./plain-schedule.css";

interface Props {
  open: boolean;
  onClose: () => void;
  /** A company and employee to start with, e.g. from a chat. */
  companyId?: string;
  employeeId?: string;
  /** A sentence to start with. */
  text?: string;
}

/**
 * "Every Monday at 9, summarise open PRs": one sentence, then a check step with
 * the next runs, the cost and what the employee may use. Nothing is saved or
 * switched on before the owner confirms that step.
 */
export function PlainScheduleDialog(props: Props) {
  // Mounted only while open, so every opening starts clean.
  return props.open ? <Steps {...props} /> : null;
}

interface Checked {
  task: string;
  when: WhenForm;
}

function Steps({ onClose, companyId, employeeId, text = "" }: Props) {
  const [sentence, setSentence] = useState(text);
  const [problem, setProblem] = useState<PhraseProblem | null>(null);
  const [checked, setChecked] = useState<Checked | null>(null);

  const read = useMutation({
    mutationFn: () => plainScheduleApi.read(sentence),
    onSuccess: (r) => {
      if (r.status === "problem") return setProblem(r.problem);
      setProblem(null);
      setChecked({ task: r.task, when: whenFromSpec(r.spec) });
    },
  });

  if (checked) return <CheckStep start={checked} companyId={companyId} employeeId={employeeId} onBack={() => setChecked(null)} onClose={onClose} />;
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("plainSchedule.title")}
      footer={
        <>
          <Button variant="ghost" onClick={() => setChecked({ task: sentence.trim(), when: emptyWhen() })}>
            {t("plainSchedule.pickTime")}
          </Button>
          <Button variant="primary" busy={read.isPending} why={!sentence.trim() && t("whyOff.write")} onClick={() => read.mutate()}>
            {t("plainSchedule.continue")}
          </Button>
        </>
      }
    >
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (sentence.trim()) read.mutate();
        }}
      >
        <Field label={t("plainSchedule.sentence")} hint={t("plainSchedule.sentenceHint")} error={problem && problemText(problem)}>
          {(p) => (
            <textarea
              className="textarea"
              rows={3}
              value={sentence}
              placeholder={t("plainSchedule.example1")}
              onChange={(e) => {
                setSentence(e.target.value);
                setProblem(null);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  e.currentTarget.form?.requestSubmit();
                }
              }}
              {...p}
            />
          )}
        </Field>
        <div className="plain-examples" role="group" aria-label={t("plainSchedule.examples")}>
          {(["example1", "example2", "example3"] as const).map((key) => (
            <Button
              key={key}
              size="sm"
              onClick={() => {
                setSentence(t(`plainSchedule.${key}`));
                setProblem(null);
              }}
            >
              {t(`plainSchedule.${key}`)}
            </Button>
          ))}
        </div>
        {read.error && <ErrorState compact error={read.error} title={t("plainSchedule.readFailed")} />}
      </form>
    </Dialog>
  );
}

function CheckStep({ start, companyId, employeeId, onBack, onClose }: { start: Checked; companyId?: string; employeeId?: string; onBack: () => void; onClose: () => void }) {
  const client = useQueryClient();
  const companies = useCompanies();
  const [task, setTask] = useState(start.task);
  const [when, setWhen] = useState(start.when);
  const [chosenCompany, setCompany] = useState(companyId ?? "");
  const [employee, setEmployee] = useState(employeeId ?? "");
  const [check, setCheck] = useState(checkForm(null));
  const [model, setModel] = useState<ModelPick | null>(null);
  // With a single company there is nothing to choose.
  const company = chosenCompany || (companies.data?.length === 1 ? companies.data[0]!.id : "");
  const org = useOrgView(company || null);
  const zone = ownTimeZone() ?? "UTC";
  const spec = specFromWhen(when);
  const source = sourceOf(check);
  // Both use what the employee may do, so without one there is nothing to look with or to work.
  const needsWho = !employee && (check.watch !== "every" || model !== null);
  const draft: ScheduledTaskDraft | null =
    spec && company && task.trim() && source !== undefined && !needsWho ? { company_id: company, employee_id: employee || null, task: task.trim(), spec, timezone: zone, check: source, model } : null;

  const create = useMutation({
    mutationFn: ({ draft, enable }: { draft: ScheduledTaskDraft; enable: boolean }) => plainScheduleApi.create(draft, enable),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t(wf.enabled ? "plainSchedule.savedOn" : "plainSchedule.savedOff", { name: wf.name }));
      onClose();
    },
  });
  const save = (enable: boolean) => draft && create.mutate({ draft, enable });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("plainSchedule.checkTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onBack}>
            {t("plainSchedule.back")}
          </Button>
          <Button disabled={!draft || create.isPending} onClick={() => save(false)}>
            {t("plainSchedule.saveOff")}
          </Button>
          <Button variant="primary" busy={create.isPending} disabled={!draft} onClick={() => save(true)}>
            {t("plainSchedule.confirm")}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label={t("plainSchedule.task")}>{(p) => <textarea className="textarea" rows={2} value={task} onChange={(e) => setTask(e.target.value)} {...p} />}</Field>
        <WhenPicker value={when} onChange={setWhen} />
        {(companies.data?.length ?? 0) !== 1 && (
          <Field label={t("plainSchedule.company")}>
            {(p) => (
              <select
                className="select"
                value={company}
                onChange={(e) => {
                  setCompany(e.target.value);
                  setEmployee("");
                }}
                {...p}
              >
                <option value="">{t("plainSchedule.chooseCompany")}</option>
                {(companies.data ?? []).map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <Field label={t("plainSchedule.who")} hint={employee || needsWho ? undefined : t("plainSchedule.nobodyHint")} error={needsWho ? t("automationCheck.needWho") : undefined}>
          {(p) => (
            <select className="select" value={employee} disabled={!company} onChange={(e) => setEmployee(e.target.value)} {...p}>
              <option value="">{t("plainSchedule.nobody")}</option>
              {(org.data?.employees ?? []).map(({ employee: e }) => (
                <option key={e.id} value={e.id}>
                  {e.name} · {e.title}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Disclosure inline title={t("automationCheck.more")} summary={t("automationCheck.moreHint")}>
          <div className="form plain-more">
            <CheckFields companyId={company || null} value={check} onChange={setCheck} />
            <ModelField value={model} onChange={setModel} />
          </div>
        </Disclosure>
        {companies.error && <ErrorState compact error={companies.error} onRetry={() => void companies.refetch()} />}
        {org.error && <ErrorState compact error={org.error} onRetry={() => void org.refetch()} />}
        {draft && <Preview draft={draft} zone={zone} />}
        {create.error && <ErrorState compact error={create.error} title={t("automations.notCreated")} />}
      </div>
    </Dialog>
  );
}

function WhenPicker({ value, onChange }: { value: WhenForm; onChange: (w: WhenForm) => void }) {
  const set = (over: Partial<WhenForm>) => onChange({ ...value, ...over });
  const interval = value.repeat === "every_hours" || value.repeat === "every_minutes";
  const toggle = (day: Weekday) => set({ days: value.days.includes(day) ? value.days.filter((d) => d !== day) : [...value.days, day] });
  return (
    <>
      <div className="plain-when">
        <Field label={t("plainSchedule.repeats")}>
          {(p) => (
            <select className="select" value={value.repeat} onChange={(e) => set({ repeat: e.target.value as Repeat })} {...p}>
              {REPEATS.map((r) => (
                <option key={r} value={r}>
                  {t(`plainSchedule.repeat.${r}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {value.repeat === "monthly" && (
          <Field label={t("plainSchedule.monthDay")}>{(p) => <input className="input" type="number" min={1} max={28} value={Number.isNaN(value.monthDay) ? "" : value.monthDay} onChange={(e) => set({ monthDay: e.target.valueAsNumber })} {...p} />}</Field>
        )}
        {interval ? (
          <Field label={t("plainSchedule.every")}>{(p) => <input className="input" type="number" min={1} value={Number.isNaN(value.every) ? "" : value.every} onChange={(e) => set({ every: e.target.valueAsNumber })} {...p} />}</Field>
        ) : (
          <Field label={t("plainSchedule.time")}>{(p) => <input className="input" type="time" value={value.time} onChange={(e) => set({ time: e.target.value })} {...p} />}</Field>
        )}
      </div>
      {value.repeat === "weekly" && (
        <div className="plain-days" role="group" aria-label={t("plainSchedule.days")}>
          {WEEKDAYS.map((d) => (
            <label key={d} className="plain-day">
              <input type="checkbox" checked={value.days.includes(d)} onChange={() => toggle(d)} aria-label={weekdayName(d)} />
              {weekdayName(d, "short")}
            </label>
          ))}
        </div>
      )}
    </>
  );
}

/** What confirming means: when it runs, what it may cost, what the employee may use. */
function Preview({ draft, zone }: { draft: ScheduledTaskDraft; zone: string }) {
  const q = useQuery({ queryKey: [...queryKeys.automations, "plain-preview", draft], queryFn: () => plainScheduleApi.preview(draft), placeholderData: keepPreviousData });
  if (q.error) return <ErrorState compact error={q.error} title={t("plainSchedule.previewFailed")} onRetry={() => void q.refetch()} />;
  if (!q.data) return <Skeleton lines={4} />;
  const cost = costLines(q.data);
  const tools = new Intl.ListFormat(getLocale(), { type: "conjunction" }).format(q.data.tools.map(toolLabel));
  return (
    <section className="plain-preview" aria-label={t("plainSchedule.preview")} aria-busy={q.isPlaceholderData}>
      <h3>{whenText(draft.spec)}</h3>
      <dl>
        <dt>{t("plainSchedule.nextRuns")}</dt>
        <dd>
          <ol>
            {q.data.next_runs.map((at) => (
              <li key={at}>
                <time dateTime={at}>{runTime(at)}</time>
              </li>
            ))}
          </ol>
          <span className="faint">{t("plainSchedule.zone", { zone })}</span>
        </dd>
        <dt>{t("plainSchedule.cost")}</dt>
        <dd>
          {draft.employee_id ? cost.run : t("plainSchedule.costNobody")}
          <br />
          {cost.month}
          {draft.check && <p className="muted">{t("automationCheck.costNote")}</p>}
          {draft.employee_id && (
            <details>
              <summary>{t("plainSchedule.costHow")}</summary>
              <p className="muted">{cost.basis}</p>
            </details>
          )}
        </dd>
        <dt>{t("plainSchedule.may")}</dt>
        <dd>
          {!draft.employee_id ? t("plainSchedule.mayNobody") : q.data.tools.length > 0 ? tools : t("plainSchedule.mayNothing")}
          <p className="faint">{t("plainSchedule.mayNote")}</p>
        </dd>
      </dl>
      {q.data.paused !== null && <p className="tone-warn">{t("plainSchedule.paused", { reason: q.data.paused })}</p>}
    </section>
  );
}
