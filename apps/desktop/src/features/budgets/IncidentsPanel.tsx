import { useQuery } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Panel, Segmented, Skeleton } from "@/components/ui";
import { budgetApi, type Incident } from "@/lib/api-budget";
import { BUDGET_KEY, INCIDENT_TONE, incidentCap, incidentUsed } from "@/lib/budget";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { ResolveDialog } from "./ResolveDialog";

/** Warnings and stops raised by caps, newest first, with the owner's decision on each. */
export function IncidentsPanel({ companyId }: { companyId: string }) {
  const [show, setShow] = useState<"open" | "all">("open");
  const [resolving, setResolving] = useState<Incident | null>(null);
  const nameOf = useEmployeeNames(companyId);
  const list = useQuery({ queryKey: [...BUDGET_KEY, "incidents", companyId, show], queryFn: () => budgetApi.incidents(companyId, show === "open") });
  const scopeName = (i: Incident) => (i.scope.employee ? (nameOf(i.scope.employee) ?? t("budgets.unknownEmployee")) : t("budgets.wholeCompany"));

  return (
    <Panel
      title={t("budgets.incidents")}
      flush
      actions={<Segmented label={t("budgets.incidentsShow")} value={show} onChange={setShow} options={[{ value: "open", label: t("budgets.openOnly") }, { value: "all", label: t("budgets.all") }]} />}
    >
      {list.error ? (
        <LoadProblem error={list.error} title={t("budgets.incidentsFailed")} onRetry={() => void list.refetch()} />
      ) : list.isPending ? (
        <Skeleton lines={3} />
      ) : list.data.length === 0 ? (
        <EmptyState icon={ShieldCheck} title={show === "open" ? t("budgets.noOpenIncidents") : t("budgets.noIncidents")} compact />
      ) : (
        <div className="table-wrap">
          <table className="table" aria-label={t("budgets.incidents")}>
            <thead>
              <tr>
                <th scope="col">{t("budgets.col.kind")}</th>
                <th scope="col">{t("budgets.col.scope")}</th>
                <th scope="col" className="num">{t("budgets.col.cap")}</th>
                <th scope="col" className="num">{t("budgets.col.usedThen")}</th>
                <th scope="col">{t("budgets.col.opened")}</th>
                <th scope="col">{t("budgets.col.decision")}</th>
              </tr>
            </thead>
            <tbody>
              {list.data.map((i) => (
                <tr key={i.id}>
                  <td>
                    <Badge tone={INCIDENT_TONE[i.kind]}>{t(`budgets.kind.${i.kind}`)}</Badge>
                  </td>
                  <td>
                    <div className="cell-stack">
                      <span>{scopeName(i)}</span>
                      <span className="faint">
                        {t(`budgets.period.${i.period}`)} · {t(`budgets.metric.${i.metric}`)}
                      </span>
                    </div>
                  </td>
                  <td className="num">{incidentCap(i)}</td>
                  <td className="num">{incidentUsed(i)}</td>
                  <td title={formatDateTime(i.opened_at)}>{formatRelative(i.opened_at)}</td>
                  <td>
                    {i.resolution ? (
                      <div className="cell-stack">
                        <span>{t(`budgets.resolution.${i.resolution}`)}</span>
                        {i.resolved_at && <span className="faint">{formatRelative(i.resolved_at)}</span>}
                        {i.note && <span className="faint selectable">{i.note}</span>}
                      </div>
                    ) : (
                      <Button size="sm" variant="primary" onClick={() => setResolving(i)}>
                        {t("budgets.decide")}
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {resolving && <ResolveDialog incident={resolving} scope={scopeName(resolving)} onClose={() => setResolving(null)} />}
    </Panel>
  );
}
