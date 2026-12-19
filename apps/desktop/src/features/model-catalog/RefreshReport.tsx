/**
 * What the last "Refresh from providers" could not store: listing entries
 * that were skipped (invalid or duplicate ids) and models whose listed price
 * was rejected (negative or not a number; stored without a price, so shown as
 * "Unknown"). Read from `catalog_refresh`'s `RefreshResult`; nothing is shown
 * when every listing was stored cleanly.
 */
import { X } from "lucide-react";
import { plural, useT } from "@/lib/i18n";
import { providerLabel } from "./logic";
import type { RefreshResult, Scope, SkippedModel } from "./types";

export interface RefreshIssue {
  scope: Scope;
  skipped: SkippedModel[];
  rejectedPrices: string[];
}

/** Applied listings that skipped a model or rejected a price, in result order. */
export function refreshIssues(result: RefreshResult | null): RefreshIssue[] {
  if (!result) return [];
  const issues: RefreshIssue[] = [];
  for (const { scope, outcome } of result.outcomes) {
    if (outcome.outcome !== "applied") continue;
    const skipped = outcome.skipped ?? [];
    const rejectedPrices = outcome.rejected_prices ?? [];
    if (skipped.length > 0 || rejectedPrices.length > 0) issues.push({ scope, skipped, rejectedPrices });
  }
  return issues;
}

export interface RefreshReportProps {
  result: RefreshResult | null;
  accountNames: ReadonlyMap<string, string>;
  onDismiss: () => void;
}

export function RefreshReport({ result, accountNames, onDismiss }: RefreshReportProps) {
  const t = useT();
  const issues = refreshIssues(result);
  if (issues.length === 0) return null;
  const skipped = issues.reduce((n, i) => n + i.skipped.length, 0);
  const rejected = issues.reduce((n, i) => n + i.rejectedPrices.length, 0);
  return (
    <section className="mc-refresh-report" aria-label={t("modelCatalog.refreshReport")}>
      <div className="mc-refresh-report-head">
        <strong>{t("modelCatalog.refreshReport")}</strong>
        <button type="button" className="mc-refresh-report-close" onClick={onDismiss} aria-label={t("modelCatalog.refreshReportDismiss")}>
          <X size={14} aria-hidden />
        </button>
      </div>
      <p>
        {[skipped > 0 ? plural("modelCatalog.skippedCount", skipped) : null, rejected > 0 ? plural("modelCatalog.rejectedPriceCount", rejected) : null].filter(Boolean).join(" ")}
      </p>
      <ul>
        {issues.map((i) => (
          <li key={i.scope.kind === "account" ? `${i.scope.provider}/${i.scope.id}` : `${i.scope.provider}/*`}>
            <span className="mc-refresh-report-scope">
              {providerLabel(i.scope.provider)}
              {i.scope.kind === "account" ? ` (${accountNames.get(i.scope.id) ?? t("modelCatalog.accountFallback")})` : ""}
            </span>
            {i.skipped.length > 0 && (
              <ul>
                {i.skipped.map((s, n) => (
                  <li key={`s${n}`}>
                    {t("modelCatalog.skippedModel", { id: s.model_id || t("modelCatalog.emptyId") })} <span className="selectable">{s.reason}</span>
                  </li>
                ))}
              </ul>
            )}
            {i.rejectedPrices.length > 0 && (
              <p>
                {t("modelCatalog.rejectedPrices")} <span className="mono selectable">{i.rejectedPrices.join(", ")}</span>
              </p>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}
