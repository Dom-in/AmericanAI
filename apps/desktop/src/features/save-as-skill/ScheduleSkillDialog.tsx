import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { useWithoutEffect } from "@/features/permissions/WithoutEffect";
import type { EmployeeId } from "@/lib/api";
import { automationsApi } from "@/lib/api-automations";
import { extensionsApi } from "@/lib/api-extensions";
import type { SkillProposal } from "@/lib/api-skill-proposals";
import { ownTimeZone } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { formatDateTime } from "@/lib/format";
import { formatDate, useT } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { formReady, MAX_TITLE, missingGrants, RHYTHMS, skillGrant, skillScheduleApi, titleFromSkill, toRequest, WEEKDAYS, type Rhythm, type ScheduleForm, type Weekday } from "./schedule";

/** 1 January 2024 was a Monday. */
const weekdayName = (day: Weekday) => formatDate(new Date(2024, 0, 1 + WEEKDAYS.indexOf(day)), { weekday: "long" });

/**
 * Has one employee follow an approved skill on a schedule, in two steps: fill
 * in who and when, then look at the coming times and switch it on. Until that
 * last button nothing runs. Mount it only while it is open.
 */
export function ScheduleSkillDialog({ proposal, onClose }: { proposal: SkillProposal; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const org = useOrgView(proposal.company_id);
  const people = (org.data?.employees ?? []).map((r) => r.employee);
  const [form, setForm] = useState<ScheduleForm>({ employee: proposal.employee_id, title: titleFromSkill(proposal.skill_name), rhythm: "weekly", day: "mon", time: "09:00" });
  const set = <K extends keyof ScheduleForm>(key: K, value: ScheduleForm[K]) => setForm((f) => ({ ...f, [key]: value }));
  const zone = ownTimeZone() ?? "UTC";
  // Whoever did the original work may have left since.
  const person = people.find((e) => e.id === form.employee) ?? null;

  const tool = skillGrant(proposal);
  const grants = useQuery({
    queryKey: [...queryKeys.extensions, "grants", proposal.company_id, person?.id],
    queryFn: () => extensionsApi.grants(proposal.company_id, person?.id ?? null),
    enabled: person !== null && tool !== null,
  });
  const missing = grants.data && tool ? missingGrants(grants.data, tool) : null;
  const canUse = missing !== null && !missing.company && !missing.employee;

  const along = useWithoutEffect(person?.id, person?.name ?? "");
  const give = useMutation({
    mutationFn: async (employee: EmployeeId) => {
      if (!tool || !missing) return;
      if (missing.company) await extensionsApi.setGrant(proposal.company_id, null, tool, true);
      if (missing.employee) await extensionsApi.setGrant(proposal.company_id, employee, tool, true, along.named);
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      void client.invalidateQueries({ queryKey: queryKeys.org });
      void client.invalidateQueries({ queryKey: GRANTS_KEY });
    },
  });
  const create = useMutation({
    mutationFn: () => skillScheduleApi.create(toRequest(proposal, form, zone)),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.automations }),
  });
  const switchOn = useMutation({
    mutationFn: (id: string) => automationsApi.setEnabled(id, true),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t("saveAsSkill.isOn", { name: wf.name }));
      onClose();
    },
  });

  const made = create.data;
  if (made) {
    return (
      <Dialog
        open
        onClose={onClose}
        title={t("saveAsSkill.confirmTitle", { name: made.workflow.name })}
        footer={
          <>
            <Button variant="ghost" onClick={onClose}>
              {t("saveAsSkill.leaveOff")}
            </Button>
            <Button variant="primary" data-autofocus busy={switchOn.isPending} onClick={() => switchOn.mutate(made.workflow.id)}>
              {t("saveAsSkill.switchOn")}
            </Button>
          </>
        }
      >
        <div className="form">
          <p>{t("saveAsSkill.savedOff")}</p>
          <div>
            <strong>{t("saveAsSkill.nextTimes")}</strong>
            <ul className="plain-list">
              {made.next_runs.map((at) => (
                <li key={at}>{formatDateTime(at)}</li>
              ))}
            </ul>
          </div>
          <p className="muted">{t("saveAsSkill.costNote", { name: person?.name ?? "" })}</p>
          {switchOn.error && <ErrorState compact error={switchOn.error} title={t("saveAsSkill.notSwitchedOn")} />}
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("saveAsSkill.scheduleTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={create.isPending} disabled={!person || !canUse || give.isPending || !formReady(form)} onClick={() => create.mutate()}>
            {t("saveAsSkill.next")}
          </Button>
        </>
      }
    >
      <div className="form">
        <p className="muted">{t("saveAsSkill.scheduleIntro", { skill: proposal.skill_name })}</p>
        {org.error && <ErrorState compact error={org.error} title={t("saveAsSkill.peopleFailed")} onRetry={() => void org.refetch()} />}
        {org.isPending && <Skeleton lines={2} />}
        {org.data && (
          <Field label={t("saveAsSkill.who")}>
            {(p) => (
              <select
                className="select"
                value={person?.id ?? ""}
                disabled={give.isPending}
                onChange={(e) => {
                  give.reset();
                  set("employee", e.target.value);
                }}
                {...p}
              >
                <option value="">{t("saveAsSkill.chooseWho")}</option>
                {people.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.name} · {e.title}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {person && missing && !canUse && (
          <div className="stack">
            <p>{t("saveAsSkill.notGiven", { name: person.name })}</p>
            {missing.employee && along.note}
            <div className="row-actions">
              <Button busy={give.isPending} disabled={!along.named} onClick={() => give.mutate(person.id)}>
                {t("saveAsSkill.give", { name: person.name })}
              </Button>
            </div>
          </div>
        )}
        {grants.error && <ErrorState compact error={grants.error} title={t("saveAsSkill.grantsFailed")} onRetry={() => void grants.refetch()} />}
        {give.error && <ErrorState compact error={give.error} title={t("saveAsSkill.notGivenError")} />}
        <Field label={t("saveAsSkill.taskTitle")}>{(p) => <input className="input" value={form.title} maxLength={MAX_TITLE} onChange={(e) => set("title", e.target.value)} {...p} />}</Field>
        <Field label={t("saveAsSkill.howOften")}>
          {(p) => (
            <select className="select" value={form.rhythm} onChange={(e) => set("rhythm", e.target.value as Rhythm)} {...p}>
              {RHYTHMS.map((r) => (
                <option key={r} value={r}>
                  {t(`saveAsSkill.rhythm.${r}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.rhythm === "weekly" && (
          <Field label={t("saveAsSkill.day")}>
            {(p) => (
              <select className="select" value={form.day} onChange={(e) => set("day", e.target.value as Weekday)} {...p}>
                {WEEKDAYS.map((d) => (
                  <option key={d} value={d}>
                    {weekdayName(d)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <Field label={t("saveAsSkill.time")} hint={t("saveAsSkill.timeHint", { zone })}>
          {(p) => <input className="input" type="time" value={form.time} onChange={(e) => set("time", e.target.value)} {...p} />}
        </Field>
        {create.error && <ErrorState compact error={create.error} title={t("saveAsSkill.notSaved")} />}
      </div>
    </Dialog>
  );
}
