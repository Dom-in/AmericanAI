import { useQuery } from "@tanstack/react-query";
import { Copy, ExternalLink } from "lucide-react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import type { SystemInfo } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { t } from "@/lib/i18n";
import { PRIVATE_SECURITY_REPORT_URL } from "./links";
import { readWindowsName, reportFacts, reportUrl } from "./report";

/** Says that the report is public and what it already contains, then opens the form in the browser. */
export function ReportDialog({ system, onClose }: { system: SystemInfo | undefined; onClose: () => void }) {
  const windows = useQuery({ queryKey: ["about", "windows"], queryFn: () => readWindowsName(), staleTime: Infinity });
  const facts = reportFacts(system, windows.data ?? "Windows");
  const url = reportUrl(facts);
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("reportProblem.title")}
      description={t("reportProblem.public")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <a className="btn btn-primary" href={url} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label: t("reportProblem.open") })} data-autofocus>
            <ExternalLink size={14} aria-hidden />
            <span>{t("reportProblem.open")}</span>
          </a>
        </>
      }
    >
      <div className="stack">
        <div>
          <p>{t("reportProblem.filled")}</p>
          <dl className="dl settings-dl report-facts">
            <dt>{t("reportProblem.version")}</dt>
            <dd className="selectable">{facts.version || t("reportProblem.unknown")}</dd>
            <dt>{t("reportProblem.windows")}</dt>
            <dd className="selectable">{facts.os}</dd>
          </dl>
        </div>
        <p>{t("reportProblem.you")}</p>
        <p>{t("reportProblem.keepOut")}</p>
        <p>
          {t("reportProblem.security")}{" "}
          <a href={PRIVATE_SECURITY_REPORT_URL} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label: t("reportProblem.securityLink") })}>
            {t("reportProblem.securityLink")}
          </a>
        </p>
        <div className="toolbar">
          <span className="muted">{t("reportProblem.noBrowser")}</span>
          <Button size="sm" icon={Copy} onClick={() => void copyText(url, t("reportProblem.copied"))}>
            {t("reportProblem.copy")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
