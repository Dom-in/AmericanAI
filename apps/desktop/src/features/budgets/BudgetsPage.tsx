import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { failText, LoadProblem } from "@/components/LoadProblem";
import { Button, Page, Panel, Skeleton, Status } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { budgetApi } from "@/lib/api-budget";
import { companySettingsApi } from "@/lib/api-company-settings";
import { BUDGET_KEY } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { CapsPanel } from "./CapsPanel";
import { IncidentsPanel } from "./IncidentsPanel";
import { SpendCheckInSetting } from "@/features/spend-check-in/SpendCheckInSetting";
import { SpendCheckIns } from "@/features/spend-check-in/SpendCheckIns";
import "./budgets.css";

export function BudgetsPage() {
  return (
    <Page wide title={t("budgets.title")} description={t("budgets.description")} actions={<CompanyPicker />}>
      <CompanyGate>
        {(companyId) => (
          <>
            <SpendCheckIns companyId={companyId} />
            <CapsPanel companyId={companyId} />
            <SpendCheckInSetting companyId={companyId} />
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
  const current = useQuery({ queryKey: [...BUDGET_KEY, "safety", companyId], queryFn: () => companySettingsApi.safety(companyId) });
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
        // Only the change that applies, and only once the current setting is known:
        // flipping a setting nobody can read would be a blind change.
        current.data ? (
          current.data.allow_unpriced ? (
            <Button size="sm" onClick={() => setAsking(false)}>
              {t("budgets.blockUnpriced")}
            </Button>
          ) : (
            <Button size="sm" onClick={() => setAsking(true)}>
              {t("budgets.allowUnpriced")}
            </Button>
          )
        ) : undefined
      }
    >
      <p>{t("budgets.unpricedBody")}</p>
      {current.error ? (
        <LoadProblem compact error={current.error} title={t("budgets.unpricedLoadFailed")} onRetry={() => void current.refetch()} />
      ) : !current.data ? (
        <Skeleton lines={1} />
      ) : current.data.allow_unpriced ? (
        <p>
          <Status tone="warn">{t("budgets.unpricedNowAllowed")}</Status>
        </p>
      ) : (
        <p>
          <Status tone="ok">{t("budgets.unpricedNowBlocked")}</Status>
        </p>
      )}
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
