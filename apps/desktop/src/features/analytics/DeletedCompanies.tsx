import { formatCompact, formatInt, formatUsd } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useDeletedCompanies } from "@/lib/queries";
import { costView } from "./cost";

/** What deleted companies used, under the name they had. Nothing when none was deleted. */
export function DeletedCompanies() {
  const rows = useDeletedCompanies().data ?? [];
  if (rows.length === 0) return null;
  return (
    <section className="rec-day">
      <h2 className="rec-day-title">{t("companyDelete.usageTitle")}</h2>
      <p className="muted">{t("companyDelete.usageHint")}</p>
      <div className="rec-table">
        <table aria-label={t("companyDelete.usageTitle")} className="table">
          <thead>
            <tr>
              <th scope="col">{t("companyDelete.company")}</th>
              <th scope="col" className="col-num">
                {t("analytics.requests")}
              </th>
              <th scope="col" className="col-num">
                {t("analytics.tokensInOut")}
              </th>
              <th scope="col" className="col-num">
                {t("records.usage.cost")}
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map(({ id, name, recorded: r }) => {
              const cost = costView({ known_cost_usd: r.known_cost_usd, requests_with_unknown_cost: r.unpriced_requests });
              return (
                <tr key={id}>
                  <td className="selectable">{t("companyDelete.deletedName", { name })}</td>
                  <td className="col-num">
                    <div className="cell-stack">
                      <span>{formatInt(r.requests)}</span>
                      {r.app_launches > 0 && (
                        <small>
                          {t("companyDelete.agentApps")}: {formatInt(r.app_launches)}
                        </small>
                      )}
                    </div>
                  </td>
                  <td className="col-num">
                    <div className="cell-stack">
                      <span>
                        {formatCompact(r.input_tokens)} / {formatCompact(r.output_tokens)}
                      </span>
                      {r.app_launches > 0 && (
                        <small>
                          {t("companyDelete.agentApps")}: {formatCompact(r.app_input_tokens)} / {formatCompact(r.app_output_tokens)}
                        </small>
                      )}
                    </div>
                  </td>
                  <td className="col-num">
                    <div className="cell-stack">
                      <span>{cost.text}</span>
                      {cost.note && <small>{cost.note}</small>}
                      {r.app_estimate_usd !== null && (
                        <small>
                          {t("companyDelete.agentApps")}: ~{formatUsd(r.app_estimate_usd)}
                        </small>
                      )}
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
