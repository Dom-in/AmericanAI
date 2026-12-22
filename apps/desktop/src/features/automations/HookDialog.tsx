import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { automationsApi } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { useAutomations, useCompanies } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { emptyHookForm, HOOK_ACTIONS, hookProblems, MAX_PER_HOUR, ownerEvents, toHookSpec, type HookForm } from "./hooks";

/** "On event": the owner picks an event and one action. The hook is created switched off. */
export function HookDialog({ open, code, onClose }: { open: boolean; /** Whether the person works with code: events of pull requests are offered only then. */ code: boolean; onClose: () => void }) {
  const companies = useCompanies();
  const automations = useAutomations();
  const client = useQueryClient();
  const [form, setForm] = useState<HookForm>(emptyHookForm);
  const set = <K extends keyof HookForm>(key: K, value: HookForm[K]) => setForm((f) => ({ ...f, [key]: value }));
  const problems = hookProblems(form);
  const targets = (automations.data ?? []).filter((a) => (a.workflow.company ?? "") === form.company);

  const create = useMutation({
    mutationFn: () => automationsApi.createHook(toHookSpec(form)),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t("automations.created", { name: wf.name }), t("automations.createdBody"));
      setForm(emptyHookForm());
      onClose();
    },
  });

  const close = () => {
    create.reset();
    onClose();
  };

  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("automationHooks.title")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={create.isPending} why={problems.length > 0 && t("whyOff.missing")} onClick={() => create.mutate()}>
            {t("automations.createOff")}
          </Button>
        </>
      }
    >
      <div className="form">
        <p className="muted">{t("automationHooks.intro")}</p>
        <Field label={t("automationHooks.name")}>{(p) => <input className="input" value={form.name} maxLength={120} onChange={(e) => set("name", e.target.value)} {...p} />}</Field>
        <Field label={t("automations.company")} optional hint={t("automations.noCompanyHint")}>
          {(p) => (
            <select className="select" value={form.company} onChange={(e) => setForm((f) => ({ ...f, company: e.target.value, target: "" }))} {...p}>
              <option value="">{t("automations.noneOption")}</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("automationHooks.when")}>
          {(p) => (
            <select className="select" value={form.event} onChange={(e) => set("event", e.target.value as HookForm["event"])} {...p}>
              {ownerEvents(code).map((ev) => (
                <option key={ev} value={ev}>
                  {t(`automationHooks.event.${ev}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("automationHooks.then")}>
          {(p) => (
            <select className="select" value={form.action} onChange={(e) => set("action", e.target.value as HookForm["action"])} {...p}>
              {HOOK_ACTIONS.map((a) => (
                <option key={a} value={a}>
                  {t(`automationHooks.action.${a}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.action === "notify" && (
          <Field label={t("automationHooks.notifyTitle")} hint={t("automationHooks.notifyHint")}>
            {(p) => <input className="input" value={form.title} onChange={(e) => set("title", e.target.value)} {...p} />}
          </Field>
        )}
        {form.action === "start_automation" && (
          <Field label={t("automationHooks.target")} hint={t("automationHooks.targetHint")}>
            {(p) => (
              <select className="select" value={form.target} onChange={(e) => set("target", e.target.value)} {...p}>
                <option value="">{t("automationHooks.chooseTarget")}</option>
                {targets.map((a) => (
                  <option key={a.workflow.id} value={a.workflow.id}>
                    {a.workflow.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {form.action === "post_webhook" && (
          <>
            <Field label={t("automationHooks.url")} hint={t("automationHooks.urlHint")}>
              {(p) => <input className="input mono" value={form.url} inputMode="url" onChange={(e) => set("url", e.target.value)} {...p} />}
            </Field>
            <Field label={t("automationHooks.secret")} optional hint={t("automationHooks.secretHint")}>
              {(p) => <input className="input mono" value={form.secretRef} onChange={(e) => set("secretRef", e.target.value)} {...p} />}
            </Field>
          </>
        )}
        <Field label={t("automationHooks.perHour")} hint={t("automationHooks.perHourHint", { max: MAX_PER_HOUR })}>
          {(p) => <input className="input" type="number" min={1} max={MAX_PER_HOUR} value={form.perHour} onChange={(e) => set("perHour", Number(e.target.value))} {...p} />}
        </Field>
        {problems.length > 0 && <p className="muted">{problems.map((k) => t(`automationHooks.${k}`)).join(" ")}</p>}
        <p className="faint">{t("automationHooks.safety")}</p>
        {create.error && <ErrorState compact error={create.error} title={t("automations.notCreated")} />}
      </div>
    </Dialog>
  );
}
