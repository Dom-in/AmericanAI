/** Free or paid use, only as the provider documents it, each with its source and checked date. */
import { ExternalLink } from "lucide-react";
import { cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { describeBillingClaim, formatCheckedOn } from "./logic";
import type { BillingClaim } from "./types";

export function BillingFacts({ claims, compact }: { claims: readonly BillingClaim[]; compact?: boolean }) {
  const t = useT();
  if (claims.length === 0) return <p className={cx("pd-billing-none", compact && "pd-billing-compact")}>{t("providerDashboard.billingNotDocumented")}</p>;
  return (
    <ul className={cx("pd-billing", compact && "pd-billing-compact")} aria-label={t("providerDashboard.billingLabel")}>
      {claims.map((c) => (
        <li key={`${c.kind}-${c.source_url}-${c.text}`} className={cx("pd-claim", c.may_end && "pd-claim-may-end")}>
          <span>{describeBillingClaim(c)}</span>{" "}
          <a className="pd-link pd-source" href={c.source_url} target="_blank" rel="noreferrer noopener">
            {t("providerDashboard.source")}
            <ExternalLink size={11} aria-hidden />
          </a>
          <span className="pd-faint"> {t("providerDashboard.checkedOn", { date: formatCheckedOn(c.checked_on) })}</span>
        </li>
      ))}
    </ul>
  );
}
