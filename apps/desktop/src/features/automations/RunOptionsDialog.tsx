import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { automationsApi, type AutomationView, type MissedRunPolicy, type RunOptions } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { plural, t } from "@/lib/i18n";
import { useAutomations } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { asksAboutMissed, changed, choices, possibleSources, RETRY_CHOICES, WAIT_CHOICES, waitUnit } from "./run-options";

/** When one automation runs, what happens to missed times, and whether a failed step is tried again. Mount it to open it. */
export function RunOptionsDialog({ view, onClose }: { view: AutomationView; onClose: () => void }) {
  const client = useQueryClient();
  const automations = useAutomations();
  const wf = view.workflow;
  const [form, setForm] = useState<RunOptions>(view.run_options);
  const set = (part: Partial<RunOptions>) => setForm((f) => ({ ...f, ...part }));
  const sources = possibleSources(view, automations.data ?? []);
  const deleted = view.run_after?.state === "deleted" ? view.run_after.workflow_id : null;

  const save = useMutation({
    mutationFn: () => automationsApi.setRunOptions(wf.id, form),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t("automationTiming.saved", { name: wf.name }));
      onClose();
    },
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("automationTiming.title", { name: wf.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={save.isPending} why={!changed(view.run_options, form) && t("whyOff.unchanged")} onClick={() => save.mutate()}>
            {t("automationTiming.save")}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label={t("automationTiming.starts")} hint={form.run_after ? t("automationTiming.afterHint") : undefined}>
          {(p) => (
            <select className="select" value={form.run_after ?? ""} onChange={(e) => set({ run_after: e.target.value || null })} {...p}>
              <option value="">{view.trigger}</option>
              {deleted && <option value={deleted}>{t("automationTiming.deletedOption")}</option>}
              {sources.map((a) => (
                <option key={a.workflow.id} value={a.workflow.id}>
                  {t("automationTiming.after", { name: a.workflow.name })}
                </option>
              ))}
            </select>
          )}
        </Field>
        {asksAboutMissed(form) && (
          <Field label={t("automationTiming.missed")}>
            {(p) => (
              <select className="select" value={form.missed ?? ""} onChange={(e) => set({ missed: e.target.value as MissedRunPolicy })} {...p}>
                <option value="run_once">{t("automationTiming.missedRunOnce")}</option>
                <option value="skip">{t("automationTiming.missedSkip")}</option>
              </select>
            )}
          </Field>
        )}
        <Field label={t("automationTiming.fails")} hint={form.retries > 0 ? t("automationTiming.retryHint") : undefined}>
          {(p) => (
            <select className="select" value={form.retries} onChange={(e) => set({ retries: Number(e.target.value) })} {...p}>
              {choices(RETRY_CHOICES, view.run_options.retries).map((n) => (
                <option key={n} value={n}>
                  {n === 0 ? t("automationTiming.noRetry") : plural("automationTiming.retry", n)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.retries > 0 && (
          <Field label={t("automationTiming.wait")} hint={form.retries > 1 ? t("automationTiming.waitHint") : undefined}>
            {(p) => (
              <select className="select" value={form.first_wait_secs} onChange={(e) => set({ first_wait_secs: Number(e.target.value) })} {...p}>
                {choices(WAIT_CHOICES, view.run_options.first_wait_secs).map((s) => {
                  const { unit, count } = waitUnit(s);
                  return (
                    <option key={s} value={s}>
                      {plural(`automationTiming.${unit}`, count)}
                    </option>
                  );
                })}
              </select>
            )}
          </Field>
        )}
        {save.error && <ErrorState compact error={save.error} title={t("automationTiming.notSaved")} />}
      </div>
    </Dialog>
  );
}
