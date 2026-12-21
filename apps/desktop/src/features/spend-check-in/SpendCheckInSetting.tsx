import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Field, Panel, Skeleton, Status } from "@/components/ui";
import type { Money } from "@/lib/api-budget";
import { spendCheckInApi } from "@/lib/api-spend-check-in";
import { BUDGET_KEY, MICROS_PER_UNIT, formatUnits, parseLimit } from "@/lib/budget";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** The amount at which each task of a company asks once. Off until the owner sets it. */
export function SpendCheckInSetting({ companyId }: { companyId: string }) {
  const client = useQueryClient();
  const [text, setText] = useState<string | null>(null);
  const [touched, setTouched] = useState(false);
  const current = useQuery({ queryKey: [...BUDGET_KEY, "check-in-amount", companyId], queryFn: () => spendCheckInApi.amount(companyId) });
  const save = useMutation({
    mutationFn: (amount: Money | null) => spendCheckInApi.setAmount(companyId, amount),
    onSuccess: (_, amount) => {
      setText(null);
      toast("success", amount ? t("spendCheckIn.saved") : t("spendCheckIn.turnedOff"));
      void client.invalidateQueries({ queryKey: BUDGET_KEY });
    },
    onError: (e) => toast("error", t("spendCheckIn.saveFailed"), failText(e)),
  });
  const amount = current.data;
  const parsed = parseLimit("money", text ?? "");
  const edit = () => {
    setTouched(false);
    setText(amount ? (amount / MICROS_PER_UNIT).toFixed(2) : "");
  };

  return (
    <Panel title={t("spendCheckIn.settingTitle")}>
      <p>{t("spendCheckIn.settingBody")}</p>
      {current.error ? (
        <LoadProblem compact error={current.error} title={t("spendCheckIn.settingLoadFailed")} onRetry={() => void current.refetch()} />
      ) : amount === undefined ? (
        <Skeleton lines={1} />
      ) : text === null ? (
        <div className="spend-check-in">
          <Status tone={amount === null ? "neutral" : "ok"}>{amount === null ? t("spendCheckIn.off") : t("spendCheckIn.on", { amount: formatUnits("money", amount) })}</Status>
          <div className="row-actions">
            {amount !== null && (
              <Button variant="ghost" busy={save.isPending} onClick={() => save.mutate(null)}>
                {t("spendCheckIn.turnOff")}
              </Button>
            )}
            <Button onClick={edit}>{amount === null ? t("spendCheckIn.setAmount") : t("spendCheckIn.changeAmount")}</Button>
          </div>
        </div>
      ) : (
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            setTouched(true);
            if (parsed.ok && parsed.limit.metric === "money") save.mutate(parsed.limit.amount);
          }}
        >
          <Field label={t("spendCheckIn.amountLabel")} hint={t("spendCheckIn.amountHint")} error={touched && !parsed.ok ? t("spendCheckIn.badAmount") : null}>
            {(p) => <input className="input" inputMode="decimal" autoFocus value={text} onChange={(e) => setText(e.target.value)} {...p} />}
          </Field>
          <div className="row-actions">
            <Button variant="ghost" onClick={() => setText(null)}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" busy={save.isPending}>
              {t("common.save")}
            </Button>
          </div>
        </form>
      )}
      <p className="muted">{t("spendCheckIn.limits")}</p>
    </Panel>
  );
}
