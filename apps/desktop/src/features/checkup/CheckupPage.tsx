import { useMutation } from "@tanstack/react-query";
import { CheckCircle2, Stethoscope } from "lucide-react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Metric, Page, Panel, Status } from "@/components/ui";
import { checkupApi } from "@/lib/api-checkup";
import { allClear, countBySeverity, sortFindings } from "@/lib/checkup";
import { formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";
import { FindingItem } from "./FindingItem";
import { StoragePanel } from "./StoragePanel";

/** "Check my setup": read-only checks run on request, with what each found. */
export function CheckupPage() {
  const run = useMutation({ mutationFn: checkupApi.run });
  const report = run.data;
  const counts = report ? countBySeverity(report.findings) : null;

  return (
    <Page
      title={t("checkup.title")}
      description={t("checkup.description")}
      actions={
        <Button variant="primary" icon={Stethoscope} busy={run.isPending} onClick={() => run.mutate()}>
          {report ? t("checkup.runAgain") : t("checkup.run")}
        </Button>
      }
    >
      {run.error && <LoadProblem error={run.error} title={t("checkup.failed")} onRetry={() => run.mutate()} />}
      {!report && !run.error && (
        <Panel>
          <EmptyState icon={Stethoscope} title={t("checkup.notRunYet")}>
            <p>{t("checkup.notRunYetBody")}</p>
          </EmptyState>
        </Panel>
      )}
      {report && counts && (
        <>
          <div className="metric-strip" role="status">
            <Metric label={t("checkup.high")} value={counts.high} tone={counts.high ? "danger" : undefined} />
            <Metric label={t("checkup.warn")} value={counts.warn} tone={counts.warn ? "warn" : undefined} />
            <Metric label={t("checkup.info")} value={counts.info} />
            <Metric label={t("checkup.ranAt")} value={formatDateTime(report.generated_at)} />
          </div>
          <Panel title={t("checkup.findings")}>
            {allClear(report) ? (
              <EmptyState icon={CheckCircle2} title={t("checkup.allClear")} compact />
            ) : report.findings.length === 0 ? (
              <p className="muted">{t("checkup.nothingFoundButIncomplete")}</p>
            ) : (
              <ul className="plain-list">
                {sortFindings(report.findings).map((f, i) => (
                  <FindingItem key={`${f.id}-${i}`} finding={f} onApplied={() => run.mutate()} />
                ))}
              </ul>
            )}
          </Panel>
          <Panel title={t("checkup.checks")}>
            <ul className="plain-list">
              {report.checks.map((c) => (
                <li key={c.group} className="row-actions">
                  {c.status.status === "ran" ? <Status tone="ok">{t("checkup.ran")}</Status> : <Status tone="warn">{t("checkup.couldNotCheck")}</Status>}
                  <span>{c.area}</span>
                  <Badge>{c.group}</Badge>
                  {c.status.status === "could_not_check" && <span className="faint selectable">{c.status.reason}</span>}
                </li>
              ))}
            </ul>
          </Panel>
        </>
      )}
      <StoragePanel />
    </Page>
  );
}
