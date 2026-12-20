import { FlaskConical } from "lucide-react";
import { Disclosure } from "@/components/Disclosure";
import { Button, Status } from "@/components/ui";
import type { ProbeReport } from "@/lib/api-model-probe";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { contextText, probeHeadline, probeTone, speedText, verdictText } from "./probe";

/** The probe column of one local model: the latest result and a button to run it. */
export function ProbeCell({ report, notRun, busy, onRun }: { report: ProbeReport | undefined; notRun: string | null; busy: boolean; onRun: () => void }) {
  return (
    <div className="cell-stack">
      {busy ? (
        <Status tone="neutral">{t("localProbe.running")}</Status>
      ) : report ? (
        <>
          <Status tone={probeTone(report)}>{probeHeadline(report)}</Status>
          <Disclosure inline title={t("aiLocal.details")}>
            <div className="cell-stack">
              <small title={report.tools.detail}>{t("localProbe.tools", { verdict: verdictText(report.tools.verdict) })}</small>
              <small title={report.structured_output.detail}>{t("localProbe.json", { verdict: verdictText(report.structured_output.verdict) })}</small>
              <small title={report.context.outcome.detail}>{t("localProbe.context", { value: contextText(report) })}</small>
              <small title={report.speed.outcome.detail}>{speedText(report)}</small>
              <small className="faint">{formatRelative(report.finished_at)}</small>
            </div>
          </Disclosure>
        </>
      ) : (
        <span className="faint">{t("localProbe.never")}</span>
      )}
      {notRun && <small role="status">{notRun}</small>}
      <div className="row-actions local-check">
        <Button size="sm" icon={FlaskConical} onClick={onRun} busy={busy}>
          {t("localProbe.run")}
        </Button>
      </div>
    </div>
  );
}
