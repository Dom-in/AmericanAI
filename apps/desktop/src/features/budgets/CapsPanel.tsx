import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { Pencil, Plus, Trash2, Wallet } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, EmptyState, IconButton, Panel, Skeleton, Status, cx } from "@/components/ui";
import { budgetApi, type Cap, type CapReading } from "@/lib/api-budget";
import { BUDGET_KEY, formatLimit, readingView } from "@/lib/budget";
import { formatDateTime } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { CapDialog } from "./CapDialog";

/** Caps for the company and its employees, each with this period's use as the backend reports it. */
export function CapsPanel({ companyId }: { companyId: string }) {
  const client = useQueryClient();
  const nameOf = useEmployeeNames(companyId);
  const caps = useQuery({ queryKey: [...BUDGET_KEY, "caps", companyId], queryFn: () => budgetApi.caps(companyId) });
  const employees = [...new Set((caps.data ?? []).map((c) => c.scope.employee).filter((e): e is string => !!e))];
  const readings = useQueries({
    queries: [null, ...employees].map((employee) => ({
      queryKey: [...BUDGET_KEY, "status", companyId, employee],
      queryFn: () => budgetApi.status(companyId, employee),
      enabled: !!caps.data,
    })),
  });
  const byCap = new Map<string, CapReading>();
  for (const q of readings) for (const r of q.data ?? []) byCap.set(r.cap.id, r);
  const readingError = readings.find((q) => q.error)?.error;

  const [editing, setEditing] = useState<Cap | "new" | null>(null);
  const [removing, setRemoving] = useState<Cap | null>(null);
  const remove = useMutation({
    mutationFn: (c: Cap) => budgetApi.removeCap(c.scope, c.period, c.limit.metric),
    onSuccess: () => {
      setRemoving(null);
      toast("success", t("budgets.capRemoved"));
      void client.invalidateQueries({ queryKey: BUDGET_KEY });
    },
    onError: (e) => toast("error", t("budgets.removeFailed"), failText(e)),
  });
  const scopeName = (c: Cap) => (c.scope.employee ? (nameOf(c.scope.employee) ?? t("budgets.unknownEmployee")) : t("budgets.wholeCompany"));

  return (
    <Panel
      title={t("budgets.caps")}
      flush
      actions={
        <Button size="sm" icon={Plus} onClick={() => setEditing("new")} disabled={!caps.data}>
          {t("budgets.addCap")}
        </Button>
      }
    >
      {caps.error ? (
        <LoadProblem error={caps.error} title={t("budgets.loadFailed")} onRetry={() => void caps.refetch()} />
      ) : caps.isPending ? (
        <Skeleton lines={3} />
      ) : caps.data.length === 0 ? (
        <EmptyState
          icon={Wallet}
          title={t("budgets.noCaps")}
          actions={
            <Button variant="primary" icon={Plus} onClick={() => setEditing("new")}>
              {t("budgets.addCap")}
            </Button>
          }
        >
          <p>{t("budgets.noCapsBody")}</p>
        </EmptyState>
      ) : (
        <>
          {readingError && <LoadProblem compact error={readingError} title={t("budgets.statusFailed")} />}
          <div className="table-wrap">
            <table className="table" aria-label={t("budgets.caps")}>
              <thead>
                <tr>
                  <th scope="col">{t("budgets.col.scope")}</th>
                  <th scope="col">{t("budgets.col.period")}</th>
                  <th scope="col" className="num">{t("budgets.col.cap")}</th>
                  <th scope="col" className="num">{t("budgets.col.used")}</th>
                  <th scope="col">{t("budgets.col.share")}</th>
                  <th scope="col" aria-label={t("budgets.col.actions")} />
                </tr>
              </thead>
              <tbody>
                {caps.data.map((c) => (
                  <CapRow key={c.id} cap={c} scope={scopeName(c)} reading={byCap.get(c.id)} onEdit={() => setEditing(c)} onRemove={() => setRemoving(c)} />
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
      {editing && <CapDialog companyId={companyId} cap={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
      <ConfirmDialog open={!!removing} onClose={() => setRemoving(null)} onConfirm={() => removing && remove.mutate(removing)} title={t("budgets.removeTitle")} confirmLabel={t("budgets.remove")} danger busy={remove.isPending}>
        {removing && <p>{t("budgets.removeBody", { scope: scopeName(removing), period: t(`budgets.period.${removing.period}`), limit: formatLimit(removing.limit) })}</p>}
      </ConfirmDialog>
    </Panel>
  );
}

function CapRow({ cap, scope, reading, onEdit, onRemove }: { cap: Cap; scope: string; reading: CapReading | undefined; onEdit: () => void; onRemove: () => void }) {
  const view = reading ? readingView(reading) : null;
  return (
    <tr>
      <td>
        <div className="cell-stack">
          <span>{scope}</span>
          <span className="faint">{t(`budgets.metric.${cap.limit.metric}`)}</span>
        </div>
      </td>
      <td>{t(`budgets.period.${cap.period}`)}</td>
      <td className="num">{formatLimit(cap.limit)}</td>
      <td className="num">
        {view ? (
          <div className="cell-stack">
            <span>{view.used}</span>
            {view.partlyUnknown && <span className="faint">{plural("budgets.unknownRequests", view.unknownRequests)}</span>}
          </div>
        ) : (
          <span className="faint">{t("budgets.notReported")}</span>
        )}
      </td>
      <td>
        {view && (
          <div className="cell-stack">
            {view.pct === null ? (
              <Status tone="warn">{t("budgets.unknown")}</Status>
            ) : (
              <div className={cx("budget-meter", `tone-${view.tone}`)} role="img" aria-label={t("budgets.usedPct", { pct: view.pct })}>
                <span className="budget-meter-fill" style={{ inlineSize: `${Math.min(100, view.pct)}%` }} />
              </div>
            )}
            {reading && <span className="faint">{t("budgets.resets", { time: formatDateTime(reading.span.end) })}</span>}
          </div>
        )}
      </td>
      <td>
        <div className="row-actions">
          <IconButton icon={Pencil} label={t("budgets.editCap")} onClick={onEdit} />
          <IconButton icon={Trash2} label={t("budgets.remove")} onClick={onRemove} />
        </div>
      </td>
    </tr>
  );
}
