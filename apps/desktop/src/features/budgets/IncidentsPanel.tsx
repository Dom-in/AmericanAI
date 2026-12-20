import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, OctagonPause } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, EmptyState, Section, Skeleton, cx } from "@/components/ui";
import { budgetApi, type Incident } from "@/lib/api-budget";
import { BUDGET_KEY, INCIDENT_TONE, incidentCap, incidentUsed } from "@/lib/budget";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { ResolveDialog } from "./ResolveDialog";

/** Warnings and stops that wait for the owner, first on the page. Nothing is shown when none wait. */
export function OpenIncidents({ companyId }: { companyId: string }) {
  const list = useIncidents(companyId, true);
  if (list.error) return <LoadProblem error={list.error} title={t("budgets.incidentsFailed")} onRetry={() => void list.refetch()} />;
  if (!list.data || list.data.length === 0) return null;
  return (
    <Section title={t("records.budgets.needYou")} count={list.data.length}>
      <IncidentList companyId={companyId} incidents={list.data} />
    </Section>
  );
}

/** Earlier warnings and stops with what was decided, loaded when the owner asks for them. */
export function IncidentHistory({ companyId }: { companyId: string }) {
  const [open, setOpen] = useState(false);
  return (
    <Section
      title={t("records.budgets.history")}
      actions={
        <Button variant="ghost" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          {open ? t("records.hide") : t("records.show")}
        </Button>
      }
    >
      {open && <HistoryBody companyId={companyId} />}
    </Section>
  );
}

function HistoryBody({ companyId }: { companyId: string }) {
  const list = useIncidents(companyId, false);
  if (list.error) return <LoadProblem error={list.error} title={t("budgets.incidentsFailed")} onRetry={() => void list.refetch()} />;
  if (list.isPending) return <Skeleton lines={3} />;
  // Open ones are already at the top of the page, with their button.
  const settled = list.data.filter((i) => i.resolution);
  if (settled.length === 0) return <EmptyState title={t("budgets.noIncidents")} compact />;
  return <IncidentList companyId={companyId} incidents={settled} />;
}

function useIncidents(companyId: string, openOnly: boolean) {
  return useQuery({ queryKey: [...BUDGET_KEY, "incidents", companyId, openOnly ? "open" : "all"], queryFn: () => budgetApi.incidents(companyId, openOnly) });
}

function IncidentList({ companyId, incidents }: { companyId: string; incidents: Incident[] }) {
  const [resolving, setResolving] = useState<Incident | null>(null);
  const nameOf = useEmployeeNames(companyId);
  const scopeName = (i: Incident) => (i.scope.employee ? (nameOf(i.scope.employee) ?? t("budgets.unknownEmployee")) : t("budgets.wholeCompany"));
  return (
    <>
      <ul className="rec-card">
        {incidents.map((i) => {
          const Icon = i.kind === "hard_stop" ? OctagonPause : AlertTriangle;
          return (
            <li key={i.id} className="rec-row">
              <span className={cx("rec-mark", !i.resolution && `tone-${INCIDENT_TONE[i.kind]}`)} aria-hidden>
                <Icon size={16} />
              </span>
              <div className="rec-text">
                <span className="rec-title">
                  <strong>{scopeName(i)}</strong>: {t(`budgets.kind.${i.kind}`)}
                </span>
                <span className="rec-meta">
                  <span>{t("records.budgets.usedOf", { used: incidentUsed(i), limit: incidentCap(i) })}</span>
                  <span>{t(`budgets.period.${i.period}`)}</span>
                  {i.resolution && (
                    <span>
                      {t(`budgets.resolution.${i.resolution}`)}
                      {i.resolved_at && `, ${formatRelative(i.resolved_at)}`}
                    </span>
                  )}
                  {i.note && <span className="selectable">{i.note}</span>}
                </span>
              </div>
              <time className="rec-time" dateTime={i.opened_at} title={formatDateTime(i.opened_at)}>
                {formatRelative(i.opened_at)}
              </time>
              {i.resolution ? (
                <span />
              ) : (
                <Button variant="primary" onClick={() => setResolving(i)}>
                  {t("budgets.decide")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      {resolving && <ResolveDialog incident={resolving} scope={scopeName(resolving)} onClose={() => setResolving(null)} />}
    </>
  );
}
