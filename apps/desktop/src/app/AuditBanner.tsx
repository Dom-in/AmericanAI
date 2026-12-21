import { ShieldAlert } from "lucide-react";
import { Link } from "react-router";
import { useAuditIntegrity } from "@/lib/queries";
import { useT } from "@/lib/i18n";
import { integrityProblems } from "@/lib/audit";

/**
 * Shown on every screen while the last verification of the security audit
 * trail found a problem (a break, a missing anchor, tampering alerts or lost
 * entries), or could not run. It stays until a verification comes back clean.
 */
export function AuditBanner() {
  const t = useT();
  const integrity = useAuditIntegrity();
  const problems = integrityProblems(integrity.data);
  if (problems.length === 0) return null;
  return (
    <div className="audit-banner" role="alert">
      <ShieldAlert size={16} aria-hidden />
      <div className="selectable">
        <strong>{t("app.auditAttention")}</strong> {problems[0]?.text}
        {problems.length > 1 && ` ${t("app.andMore", { count: problems.length - 1 })}`}
      </div>
      <Link to="/audit" className="btn btn-secondary btn-sm">
        <span>{t("app.openAuditLog")}</span>
      </Link>
    </div>
  );
}
