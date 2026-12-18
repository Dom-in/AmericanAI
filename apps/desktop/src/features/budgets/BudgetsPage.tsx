import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { Button, Page, Panel } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { budgetApi } from "@/lib/api-budget";
import { BUDGET_KEY } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { CapsPanel } from "./CapsPanel";
import { IncidentsPanel } from "./IncidentsPanel";
import "./budgets.css";

export function BudgetsPage() {
  return (
    <Page wide title={t("budgets.title")} description={t("budgets.description")} actions={<CompanyPicker />}>
      <CompanyGate>
        {(companyId) => (
          <>
            <CapsPanel companyId={companyId} />
            <IncidentsPanel companyId={companyId} />
            <UnpricedPanel companyId={companyId} />
          </>
        )}
      </CompanyGate>
    </Page>
  );
}

/** Whether unattended work may go on when a money cap applies but some prices are unknown. */
function UnpricedPanel({ companyId }: { companyId: string }) {
  const client = useQueryClient();
  const [asking, setAsking] = useState<boolean | null>(null);
  const save = useMutation({
    mutationFn: (allow: boolean) => budgetApi.setAllowUnpriced(companyId, allow),
    onSuccess: (_, allow) => {
      setAsking(null);
      toast("success", allow ? t("budgets.unpricedAllowed") : t("budgets.unpricedBlocked"));
      void client.invalidateQueries({ queryKey: BUDGET_KEY });
    },
    onError: (e) => toast("error", t("budgets.saveFailed"), failText(e)),
  });
  return (
    <Panel
      title={t("budgets.unpricedTitle")}
      actions={
        <>
          <Button size="sm" variant="ghost" onClick={() => setAsking(false)}>
            {t("budgets.blockUnpriced")}
          </Button>
          <Button size="sm" onClick={() => setAsking(true)}>
            {t("budgets.allowUnpriced")}
          </Button>
        </>
      }
    >
      <p>{t("budgets.unpricedBody")}</p>
      <p className="muted">{t("budgets.unpricedDefault")}</p>
      <ConfirmDialog
        open={asking !== null}
        onClose={() => setAsking(null)}
        onConfirm={() => asking !== null && save.mutate(asking)}
        title={asking ? t("budgets.allowUnpriced") : t("budgets.blockUnpriced")}
        confirmLabel={asking ? t("budgets.allowUnpriced") : t("budgets.blockUnpriced")}
        danger={asking === true}
        busy={save.isPending}
      >
        <p>{asking ? t("budgets.allowUnpricedBody") : t("budgets.blockUnpricedBody")}</p>
      </ConfirmDialog>
    </Panel>
  );
}
