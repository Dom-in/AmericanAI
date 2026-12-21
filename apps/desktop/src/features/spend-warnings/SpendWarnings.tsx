import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { failText, LoadProblem } from "@/components/LoadProblem";
import { Button, Panel, Status } from "@/components/ui";
import { budgetApi, type SpendWarning } from "@/lib/api-budget";
import { BUDGET_KEY } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { spendWarningKey, spendWarningText } from "./text";
import "./spend-warnings.css";

/** Spend is recorded by every model call, which raises no budget event: look again every minute. */
const REFRESH_MS = 60_000;

const warningsQuery = (companyId: string) => ({
  queryKey: [...BUDGET_KEY, "spend-warnings", companyId],
  queryFn: () => budgetApi.spendWarnings(companyId),
  refetchInterval: REFRESH_MS,
});

/**
 * Money limits whose known spend this period reached 70% or 85%. Each shows until somebody closes it,
 * once per threshold and period. Renders nothing when there is none, so it can sit on any screen.
 * It only tells: the limit itself is changed on the budget page. `quiet` leaves a failed read out, for a
 * page that shows several companies: one of them says it.
 */
export function SpendWarnings({ companyId, showLink = false, quiet = false }: { companyId: string; showLink?: boolean; quiet?: boolean }) {
  const client = useQueryClient();
  const nameOf = useEmployeeNames(companyId);
  const warnings = useQuery(warningsQuery(companyId));
  const dismiss = useMutation({
    mutationFn: (w: SpendWarning) => budgetApi.dismissSpendWarning(w.cap.id, w.span.start, w.threshold),
    onError: (e) => toast("error", t("spendWarning.dismissFailed"), failText(e)),
    onSettled: () => client.invalidateQueries({ queryKey: [...BUDGET_KEY, "spend-warnings"] }),
  });
  if (warnings.error && quiet) return null;
  if (warnings.error) return <LoadProblem compact error={warnings.error} title={t("spendWarning.loadFailed")} onRetry={() => void warnings.refetch()} />;
  const items = warnings.data ?? [];
  if (items.length === 0) return null;
  const who = (w: SpendWarning) => (w.cap.scope.employee ? (nameOf(w.cap.scope.employee) ?? t("budgets.unknownEmployee")) : t("budgets.wholeCompany"));
  return (
    <Panel title={t("spendWarning.title")} actions={showLink ? <Link to="/budgets" className="link-btn">{t("spendWarning.openBudgets")}</Link> : undefined}>
      <ul className="spend-warnings">
        {items.map((w) => (
          <li key={spendWarningKey(w)}>
            <SpendWarningRow warning={w} who={who(w)} busy={dismiss.isPending && dismiss.variables === w} onDismiss={() => dismiss.mutate(w)} />
          </li>
        ))}
      </ul>
    </Panel>
  );
}

export function SpendWarningRow({ warning, who, busy, onDismiss }: { warning: SpendWarning; who: string; busy: boolean; onDismiss: () => void }) {
  const text = spendWarningText(warning, who);
  return (
    <div className="spend-warning">
      <div className="cell-stack">
        <Status tone={warning.threshold >= 85 ? "danger" : "warn"}>{text.headline}</Status>
        <span className="muted">{text.amounts}</span>
        {text.unknown && <span className="muted">{text.unknown}</span>}
      </div>
      <Button busy={busy} onClick={onDismiss}>
        {t("spendWarning.dismiss")}
      </Button>
    </div>
  );
}
