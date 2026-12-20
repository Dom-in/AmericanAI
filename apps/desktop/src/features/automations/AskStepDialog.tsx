import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { automationsApi, type Workflow } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { askableSteps, askForm, askProblems, MAX_HOURS, MAX_QUESTION, questionBefore, stepLabel, toAskStep, UNANSWERED, type AskForm, type AskStep } from "./ask";

/** "Ask me first": the automation stops before a step and waits for the owner's yes. */
export function AskStepDialog({ workflow, onClose }: { workflow: Workflow; onClose: () => void }) {
  const client = useQueryClient();
  const steps = askableSteps(workflow);
  const suggestion = (id: string) => {
    const step = steps.find((s) => s.id === id);
    return step ? t("automationAsk.suggestion", { step: stepLabel(step) }) : "";
  };
  // Open on the step that already asks; otherwise on the last one, usually the one that sends or posts.
  const first = steps.find((s) => questionBefore(workflow, s.id)) ?? steps[steps.length - 1];
  const [stepId, setStepId] = useState(first?.id ?? "");
  const [form, setForm] = useState<AskForm>(() => askForm(workflow, stepId, suggestion(stepId)));
  const asks = questionBefore(workflow, stepId) !== null;
  const problems = askProblems(form);

  const choose = (id: string) => {
    setStepId(id);
    setForm(askForm(workflow, id, suggestion(id)));
  };
  const save = useMutation({
    mutationFn: (ask: AskStep | null) => automationsApi.setAsk(workflow.id, stepId, ask),
    onSuccess: (_wf, ask) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", ask ? t("automationAsk.saved") : t("automationAsk.removed"), t("automationAsk.fromNextRun"));
      onClose();
    },
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("automationAsk.title", { name: workflow.name })}
      footer={
        <>
          {asks && (
            <Button variant="danger-quiet" busy={save.isPending && save.variables === null} disabled={save.isPending} onClick={() => save.mutate(null)}>
              {t("automationAsk.remove")}
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={save.isPending && save.variables !== null} disabled={save.isPending || !stepId || problems.length > 0} onClick={() => save.mutate(toAskStep(form))}>
            {t("automationAsk.save")}
          </Button>
        </>
      }
    >
      <div className="form">
        <p className="muted">{t("automationAsk.intro")}</p>
        {steps.length > 1 && (
          <Field label={t("automationAsk.step")}>
            {(p) => (
              <select className="select" value={stepId} onChange={(e) => choose(e.target.value)} {...p}>
                {steps.map((s) => (
                  <option key={s.id} value={s.id}>
                    {stepLabel(s)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <Field label={t("automationAsk.question")}>
          {(p) => <input className="input" value={form.question} maxLength={MAX_QUESTION} onChange={(e) => setForm((f) => ({ ...f, question: e.target.value }))} {...p} />}
        </Field>
        <Field label={t("automationAsk.unanswered")} hint={t("automationAsk.never")}>
          {(p) => (
            <select className="select" value={form.choice} onChange={(e) => setForm((f) => ({ ...f, choice: e.target.value as AskForm["choice"] }))} {...p}>
              {UNANSWERED.map((c) => (
                <option key={c} value={c}>
                  {t(`automationAsk.choice.${c}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.choice !== "wait" && (
          <Field label={t(`automationAsk.hours.${form.choice}`)}>
            {(p) => <input className="input" type="number" min={1} max={MAX_HOURS} value={form.hours} onChange={(e) => setForm((f) => ({ ...f, hours: Number(e.target.value) }))} {...p} />}
          </Field>
        )}
        {problems.length > 0 && <p className="muted">{problems.map((k) => t(`automationAsk.${k}`, { max: MAX_HOURS })).join(" ")}</p>}
        {save.error && <ErrorState compact error={save.error} title={t("automationAsk.failed")} />}
      </div>
    </Dialog>
  );
}
