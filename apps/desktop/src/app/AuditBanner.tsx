import { ShieldAlert } from "lucide-react";
import { Link } from "react-router";
import { useAuditIntegrity } from "@/lib/queries";

/**
 * Shown on every screen while the last verification of the security audit
 * trail found a problem (a break, a missing anchor, tampering alerts or lost
 * entries), or could not run. It stays until a verification comes back clean.
 */
export function AuditBanner() {
  const integrity = useAuditIntegrity();
  const problems = integrity.data?.problems ?? [];
  if (problems.length === 0) return null;
  return (
    <div className="audit-banner" role="alert">
      <ShieldAlert size={16} aria-hidden />
      <div className="selectable">
        <strong>The security audit trail needs attention.</strong> {problems[0]}
        {problems.length > 1 && ` (and ${problems.length - 1} more)`}
      </div>
      <Link to="/audit" className="btn btn-secondary btn-sm">
        <span>Open the audit log</span>
      </Link>
    </div>
  );
}
