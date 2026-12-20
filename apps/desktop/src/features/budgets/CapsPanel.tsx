import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { Building2, Pencil, Plus, Trash2, Wallet } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, EmptyState, IconButton, Section, Skeleton, Status, cx } from "@/components/ui";
import { Avatar } from "@/components/work";
import { budgetApi, type Cap, type CapReading } from "@/lib/api-budget";
import { BUDGET_KEY, formatLimit, readingView } from "@/lib/budget";
import { formatDateTime } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { CapDialog } from "./CapDialog";

/** Limits for the company and its employees, each with this period's use as the backend reports it. */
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
  const some = (caps.data ?? []).length > 0;

  return (
    <Section
      title={t("budgets.caps")}
      actions={
        // The empty state has its own button: one obvious next step, not two.
        some && (
          <Button icon={Plus} onClick={() => setEditing("new")}>
            {t("budgets.addCap")}
          </Button>
        )
      }
    >
      {caps.error ? (
        <LoadProblem error={caps.error} title={t("budgets.loadFailed")} onRetry={() => void caps.refetch()} />
      ) : caps.isPending ? (
        <Skeleton lines={3} />
      ) : !some ? (
        <div className="rec-empty">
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
        </div>
      ) : (
        <>
          {readingError && <LoadProblem compact error={readingError} title={t("budgets.statusFailed")} />}
          <ul className="rec-card" aria-label={t("budgets.caps")}>
            {caps.data.map((c) => (
              <CapRow key={c.id} cap={c} scope={scopeName(c)} reading={byCap.get(c.id)} onEdit={() => setEditing(c)} onRemove={() => setRemoving(c)} />
            ))}
          </ul>
        </>
      )}
      {editing && <CapDialog companyId={companyId} cap={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
      <ConfirmDialog open={!!removing} onClose={() => setRemoving(null)} onConfirm={() => removing && remove.mutate(removing)} title={t("budgets.removeTitle")} confirmLabel={t("budgets.remove")} danger busy={remove.isPending}>
        {removing && <p>{t("budgets.removeBody", { scope: scopeName(removing), period: t(`budgets.period.${removing.period}`), limit: formatLimit(removing.limit) })}</p>}
      </ConfirmDialog>
    </Section>
  );
}

/** One limit in a sentence, "$12.40 of $50.00 used", over a bar of the same two recorded figures. */
function CapRow({ cap, scope, reading, onEdit, onRemove }: { cap: Cap; scope: string; reading: CapReading | undefined; onEdit: () => void; onRemove: () => void }) {
  const view = reading ? readingView(reading) : null;
  return (
    <li className="budget-row">
      {cap.scope.employee ? (
        <Avatar id={cap.scope.employee} name={scope} />
      ) : (
        <span className="rec-mark" aria-hidden>
          <Building2 size={16} />
        </span>
      )}
      <div className="rec-text">
        <strong className="rec-title">{scope}</strong>
        <span className="rec-meta">{t(`records.budgets.per.${cap.period}`, { limit: formatLimit(cap.limit) })}</span>
      </div>
      <div className="budget-use">
        {view ? (
          <>
            <span className="budget-use-line">
              <span>{t("records.budgets.usedOf", { used: view.used, limit: view.cap })}</span>
              {view.pct === null ? <Status tone="warn">{t("budgets.unknown")}</Status> : <span className={cx("num", view.tone !== "ok" && `tone-${view.tone}`)}>{view.pct}%</span>}
            </span>
            {view.pct !== null && (
              <span className={cx("budget-meter", `tone-${view.tone}`)} role="img" aria-label={t("budgets.usedPct", { pct: view.pct })}>
                <span className="budget-meter-fill" style={{ inlineSize: `${Math.min(100, view.pct)}%` }} />
              </span>
            )}
            <span className="rec-meta">
              {reading && <span>{t("budgets.resets", { time: formatDateTime(reading.span.end) })}</span>}
              {view.partlyUnknown && <span>{plural("budgets.unknownRequests", view.unknownRequests)}</span>}
            </span>
          </>
        ) : (
          <span className="faint">{t("budgets.notReported")}</span>
        )}
      </div>
      <div className="row-actions">
        <IconButton icon={Pencil} label={t("budgets.editCap")} onClick={onEdit} />
        <IconButton icon={Trash2} label={t("budgets.remove")} onClick={onRemove} />
      </div>
    </li>
  );
}
