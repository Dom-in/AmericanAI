import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { budgetApi, type Incident, type Resolution } from "@/lib/api-budget";
import { BUDGET_KEY, choicesFor, incidentCap, incidentUsed, parseLimit, type ResolutionChoice } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** The owner's decision on one incident: raise the cap, keep work paused, or dismiss a warning. */
export function ResolveDialog({ incident, scope, onClose }: { incident: Incident; scope: string; onClose: () => void }) {
  const client = useQueryClient();
  const choices = choicesFor(incident.kind);
  const [choice, setChoice] = useState<ResolutionChoice>(choices[0]!);
  const [amount, setAmount] = useState("");
  const [note, setNote] = useState("");
  const [touched, setTouched] = useState(false);
  const parsed = parseLimit(incident.metric, amount, incident.currency ?? undefined);
  const resolution: Resolution | null = choice === "raise_and_resume" ? (parsed.ok ? { choice, new_limit: parsed.limit } : null) : { choice };
  const save = useMutation({
    mutationFn: (r: Resolution) => budgetApi.resolveIncident(incident.id, r, note.trim() || null),
    onSuccess: () => {
      toast("success", t("budgets.decided"));
      void client.invalidateQueries({ queryKey: BUDGET_KEY });
      onClose();
    },
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("budgets.decideTitle", { kind: t(`budgets.kind.${incident.kind}`) })}
      description={t("budgets.decideSummary", { scope, cap: incidentCap(incident), used: incidentUsed(incident) })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="budget-resolve" busy={save.isPending}>
            {t("budgets.confirmDecision")}
          </Button>
        </>
      }
    >
      <form
        id="budget-resolve"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (resolution) save.mutate(resolution);
        }}
      >
        <fieldset className="budget-choices">
          <legend className="field-label">{t("budgets.choice")}</legend>
          {choices.map((c) => (
            <label key={c} className="check-row">
              <input type="radio" name="budget-choice" value={c} checked={choice === c} onChange={() => setChoice(c)} />
              <span className="cell-stack">
                <span>{t(`budgets.choice.${c}`)}</span>
                <span className="faint">{t(`budgets.choiceHint.${c}`)}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {choice === "raise_and_resume" && (
          <Field label={incident.metric === "money" ? t("budgets.newCapUsd") : t("budgets.newCapTokens")} hint={t("budgets.newCapHint")} error={touched && !parsed.ok ? parsed.problem : null}>
            {(p) => <input className="input" inputMode={incident.metric === "money" ? "decimal" : "numeric"} value={amount} onChange={(e) => setAmount(e.target.value)} {...p} />}
          </Field>
        )}
        <Field label={t("budgets.note")} optional>
          {(p) => <input className="input" value={note} onChange={(e) => setNote(e.target.value)} {...p} />}
        </Field>
        {save.error && <LoadProblem compact error={save.error} title={t("budgets.decideFailed")} />}
      </form>
    </Dialog>
  );
}
