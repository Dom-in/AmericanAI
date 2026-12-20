import { useMutation } from "@tanstack/react-query";
import { CheckCircle2, Stethoscope, TriangleAlert, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Page, Status, cx } from "@/components/ui";
import { checkupApi, type CheckupReport } from "@/lib/api-checkup";
import { allClear, countBySeverity, sortFindings } from "@/lib/checkup";
import { formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";
import { FindingItem } from "./FindingItem";
import { StoragePanel } from "./StoragePanel";
import "./checkup.css";

/** "Check my setup": read-only checks run on request, with what each found. */
export function CheckupPage() {
  const run = useMutation({ mutationFn: checkupApi.run });
  const report = run.data;

  return (
    <Page
      title={t("checkup.title")}
      description={t("checkupSimple.description")}
      actions={
        report && (
          <Button icon={Stethoscope} busy={run.isPending} onClick={() => run.mutate()}>
            {t("checkup.runAgain")}
          </Button>
        )
      }
    >
      {run.error && <LoadProblem error={run.error} title={t("checkup.failed")} onRetry={() => run.mutate()} />}
      {!report && !run.error && (
        <CheckupHero
          icon={Stethoscope}
          title={t("checkup.notRunYet")}
          action={
            <Button variant="primary" icon={Stethoscope} busy={run.isPending} onClick={() => run.mutate()}>
              {t("checkup.run")}
            </Button>
          }
        >
          {t("checkupSimple.start")}
        </CheckupHero>
      )}
      {report && (
        <>
          <Outcome report={report} />
          {report.findings.length > 0 && (
            <ul className="checkup-list" aria-label={t("checkup.findings")}>
              {sortFindings(report.findings).map((f, i) => (
                <FindingItem key={`${f.id}-${i}`} finding={f} onApplied={() => run.mutate()} />
              ))}
            </ul>
          )}
          <Checks report={report} />
        </>
      )}
      <StoragePanel />
    </Page>
  );
}

/** The answer in one line. A check that could not run is never counted as fine. */
export function Outcome({ report }: { report: CheckupReport }) {
  const n = report.findings.length;
  const skipped = report.checks.filter((c) => c.status.status === "could_not_check").length;
  const when = t("checkupSimple.when", { when: formatDateTime(report.generated_at) });
  const urgent = countBySeverity(report.findings).high;
  if (allClear(report))
    return (
      <CheckupHero icon={CheckCircle2} tone="ok" title={t("checkupSimple.allClear")}>
        {when}
      </CheckupHero>
    );
  return (
    <CheckupHero
      icon={TriangleAlert}
      tone={urgent > 0 ? "danger" : "warn"}
      title={n === 0 ? t("checkupSimple.incomplete") : t("checkupSimple.found", { count: n })}
    >
      {urgent > 0 && <>{t("checkupSimple.urgent", { count: urgent })} </>}
      {skipped > 0 && <>{t("checkupSimple.skipped", { count: skipped })} </>}
      {when}
    </CheckupHero>
  );
}

function CheckupHero({ icon: Icon, tone, title, children, action }: { icon: LucideIcon; tone?: "ok" | "warn" | "danger"; title: string; children: ReactNode; action?: ReactNode }) {
  return (
    <section className="checkup-hero" role="status">
      <span className={cx("checkup-hero-icon", tone && `is-${tone}`)} aria-hidden>
        <Icon size={22} />
      </span>
      <div className="checkup-hero-text">
        <h2>{title}</h2>
        <p>{children}</p>
      </div>
      {action}
    </section>
  );
}

/** What was looked at. Opens by itself when something could not be checked. */
export function Checks({ report }: { report: CheckupReport }) {
  const skipped = report.checks.some((c) => c.status.status === "could_not_check");
  return (
    <details className="checkup-checks" open={skipped || undefined}>
      <summary>{t("checkupSimple.checks", { count: report.checks.length })}</summary>
      <ul>
        {report.checks.map((c) => (
          <li key={c.group}>
            {c.status.status === "ran" ? <Status tone="ok">{t("checkup.ran")}</Status> : <Status tone="warn">{t("checkup.couldNotCheck")}</Status>}
            <span>{c.area}</span>
            {c.status.status === "could_not_check" && <span className="faint selectable">{c.status.reason}</span>}
          </li>
        ))}
      </ul>
    </details>
  );
}
