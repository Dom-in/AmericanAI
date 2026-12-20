import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Field, Segmented } from "@/components/ui";
import { budgetApi, type Cap, type Metric, type Period } from "@/lib/api-budget";
import { BUDGET_KEY, limitInputValue, parseLimit } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";

/** Add a cap, or change the amount of an existing one (scope, period and metric identify a cap). */
export function CapDialog({ companyId, cap, onClose }: { companyId: string; cap: Cap | null; onClose: () => void }) {
  const client = useQueryClient();
  const org = useOrgView(companyId);
  const [employee, setEmployee] = useState<string>(cap?.scope.employee ?? "");
  const [period, setPeriod] = useState<Period>(cap?.period ?? "monthly");
  const [metric, setMetric] = useState<Metric>(cap?.limit.metric ?? "money");
  const [amount, setAmount] = useState(cap ? limitInputValue(cap.limit) : "");
  const [touched, setTouched] = useState(false);
  const parsed = parseLimit(metric, amount);
  const save = useMutation({
    mutationFn: () => {
      if (!parsed.ok) throw new Error(parsed.problem);
      return budgetApi.setCap({ company: companyId, employee: employee || null }, period, parsed.limit);
    },
    onSuccess: () => {
      toast("success", t("budgets.capSaved"));
      void client.invalidateQueries({ queryKey: BUDGET_KEY });
      onClose();
    },
  });
  const fixed = cap !== null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={fixed ? t("budgets.editCap") : t("budgets.addCap")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="budget-cap" busy={save.isPending}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="budget-cap"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (parsed.ok) save.mutate();
        }}
      >
        <Field label={t("budgets.col.scope")}>
          {(p) => (
            <select className="select" value={employee} disabled={fixed} onChange={(e) => setEmployee(e.target.value)} {...p}>
              <option value="">{t("budgets.wholeCompany")}</option>
              {(org.data?.employees ?? []).map((r) => (
                <option key={r.employee.id} value={r.employee.id}>
                  {r.employee.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {!fixed && (
          <>
            <div className="field">
              <span className="field-label" aria-hidden>
                {t("budgets.col.period")}
              </span>
              <Segmented label={t("budgets.col.period")} value={period} onChange={setPeriod} options={[{ value: "daily", label: t("budgets.period.daily") }, { value: "monthly", label: t("budgets.period.monthly") }]} />
            </div>
            <div className="field">
              <span className="field-label" aria-hidden>
                {t("budgets.metricLabel")}
              </span>
              <Segmented label={t("budgets.metricLabel")} value={metric} onChange={setMetric} options={[{ value: "money", label: t("budgets.metric.money") }, { value: "tokens", label: t("budgets.metric.tokens") }]} />
            </div>
          </>
        )}
        <Field label={metric === "money" ? t("budgets.amountUsd") : t("budgets.amountTokens")} hint={metric === "money" ? t("budgets.amountUsdHint") : t("budgets.amountTokensHint")} error={touched && !parsed.ok ? parsed.problem : null}>
          {(p) => <input className="input" inputMode={metric === "money" ? "decimal" : "numeric"} value={amount} onChange={(e) => setAmount(e.target.value)} {...p} />}
        </Field>
        <p className="muted">{t("budgets.capRules")}</p>
        {save.error && <LoadProblem compact error={save.error} title={t("budgets.saveFailed")} />}
      </form>
    </Dialog>
  );
}
