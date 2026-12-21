import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ShieldAlert, ShieldCheck, ShieldQuestion } from "lucide-react";
import { useState } from "react";
import { Badge, Button, ErrorState, Skeleton, cx } from "@/components/ui";
import { auditApi } from "@/lib/api-audit";
import { describeAnchor, integrityProblems } from "@/lib/audit";
import { RawDetail } from "@/components/BackendReason";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useAuditIntegrity } from "@/lib/queries";
import { toast } from "@/lib/toast";

/**
 * Whether the stored trail still checks out: one line and one button. The counts behind it
 * open on request; problems are always spelled out.
 */
export function IntegrityCard() {
  const client = useQueryClient();
  const integrity = useAuditIntegrity();
  const [open, setOpen] = useState(false);
  const verify = useMutation({
    mutationFn: auditApi.auditVerify,
    onSuccess: (result) => {
      client.setQueryData(queryKeys.auditIntegrity, result);
      const intact = result.problems.length === 0;
      toast(intact ? "success" : "error", intact ? t("audit.intactToast") : t("audit.needsAttentionToast"));
    },
    onError: (e) => toast("error", t("audit.verifyFailed"), e.message),
  });
  if (integrity.error) return <ErrorState compact error={integrity.error} title={t("audit.resultFailed")} onRetry={() => void integrity.refetch()} />;
  const data = integrity.data;
  const report = data?.report ?? null;
  const state = !data ? "unchecked" : data.problems.length === 0 ? "intact" : "problem";
  const Icon = state === "intact" ? ShieldCheck : state === "problem" ? ShieldAlert : ShieldQuestion;
  return (
    <section className="rec-status" aria-label={t("audit.integrity")}>
      {integrity.isPending ? (
        <Skeleton lines={1} />
      ) : (
        <div className="rec-status-line">
          <span className={cx("rec-mark", state === "intact" && "tone-ok", state === "problem" && "tone-danger")} aria-hidden>
            <Icon size={16} />
          </span>
          <div className="rec-text">
            <strong>{t(`records.audit.${state}`)}</strong>
            <span className="rec-meta">{data ? t("audit.checked", { when: formatRelative(data.checked_at) }) : t("audit.notVerified")}</span>
          </div>
          <div className="rec-status-actions">
            {report && (
              <Button size="sm" variant="ghost" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
                {t("records.details")}
              </Button>
            )}
            <Button size="sm" onClick={() => verify.mutate()} busy={verify.isPending}>
              {t("records.audit.check")}
            </Button>
          </div>
        </div>
      )}
      {data && data.problems.length > 0 && (
        <ul className="plain-list selectable">
          {integrityProblems(data).map((p) => (
            <li key={p.text}>
              {p.text}
              <RawDetail detail={p.detail} />
            </li>
          ))}
        </ul>
      )}
      {open && report && (
        <div className="toolbar">
          <Badge>{t("audit.nChecked", { count: report.entries_checked })}</Badge>
          {report.segments_checked > 0 && <Badge>{t("audit.nSegments", { count: report.segments_checked })}</Badge>}
          <Badge tone={report.anchor === "missing" ? "danger" : "neutral"}>{describeAnchor(report.anchor)}</Badge>
          <Badge tone={report.tamper_alerts > 0 ? "danger" : "neutral"}>{t("audit.nTamper", { count: report.tamper_alerts })}</Badge>
          <Badge tone={report.recording_gaps > 0 ? "warn" : "neutral"}>{t("audit.nGaps", { count: report.recording_gaps })}</Badge>
          <Badge tone={report.lost_entries > 0 ? "warn" : "neutral"}>{t("audit.nLost", { count: report.lost_entries })}</Badge>
        </div>
      )}
    </section>
  );
}
