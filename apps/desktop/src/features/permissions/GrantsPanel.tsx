import { useQuery } from "@tanstack/react-query";
import { KeyRound } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Panel, Skeleton, Switch } from "@/components/ui";
import { RiskMark } from "@/components/work";
import { grantsApi, type Grant } from "@/lib/api-grants";
import { formatDateTime, formatRelative, humanize } from "@/lib/format";
import { GRANTS_KEY, GRANT_TONE, grantState, sortGrants } from "@/lib/grants";
import { plural, t } from "@/lib/i18n";
import { useEmployeeNames } from "@/lib/useEmployeeNames";
import { RevokeDialog } from "./RevokeDialog";

export function GrantsPanel({ companyId }: { companyId: string }) {
  const [inactive, setInactive] = useState(false);
  const [revoking, setRevoking] = useState<Grant | null>(null);
  const nameOf = useEmployeeNames(companyId);
  const list = useQuery({ queryKey: [...GRANTS_KEY, "list", companyId, inactive], queryFn: () => grantsApi.list(companyId, null, inactive) });
  const now = new Date();

  return (
    <Panel title={t("permissions.grants")} flush actions={<Switch label={t("permissions.showEnded")} checked={inactive} onChange={setInactive} />}>
      {list.error ? (
        <LoadProblem error={list.error} title={t("permissions.loadFailed")} onRetry={() => void list.refetch()} />
      ) : list.isPending ? (
        <Skeleton lines={3} />
      ) : list.data.length === 0 ? (
        <EmptyState icon={KeyRound} title={t("permissions.noGrants")}>
          <p>{t("permissions.noGrantsBody")}</p>
        </EmptyState>
      ) : (
        <div className="table-wrap">
          <table className="table" aria-label={t("permissions.grants")}>
            <thead>
              <tr>
                <th scope="col">{t("permissions.col.employee")}</th>
                <th scope="col">{t("permissions.col.what")}</th>
                <th scope="col">{t("permissions.col.risk")}</th>
                <th scope="col">{t("permissions.col.state")}</th>
                <th scope="col" className="num">{t("permissions.col.used")}</th>
                <th scope="col" aria-label={t("permissions.col.actions")} />
              </tr>
            </thead>
            <tbody>
              {sortGrants(list.data, now).map((g) => {
                const state = grantState(g, now);
                return (
                  <tr key={g.id}>
                    <td>
                      <Link to={`/employees/${g.employee}`}>{nameOf(g.employee) ?? t("permissions.employee")}</Link>
                    </td>
                    <td>
                      <div className="cell-stack">
                        <span className="selectable">{g.summary}</span>
                        <span className="faint">
                          <span className="mono">{g.tool}</span> · {humanize(g.action)} · {t(`permissions.kind.${g.kind}`)}
                        </span>
                      </div>
                    </td>
                    <td>
                      <RiskMark risk={g.max_risk} />
                    </td>
                    <td>
                      <div className="cell-stack">
                        <Badge tone={GRANT_TONE[state]}>{t(`permissions.state.${state}`)}</Badge>
                        <span className="faint" title={formatDateTime(g.expires_at)}>
                          {state === "revoked" && g.revoked_at ? t("permissions.revokedWhen", { when: formatRelative(g.revoked_at) }) : t("permissions.expires", { when: formatDateTime(g.expires_at) })}
                        </span>
                      </div>
                    </td>
                    <td className="num">
                      <div className="cell-stack">
                        <span>{plural("permissions.uses", g.use_count)}</span>
                        {g.last_used_at && <span className="faint">{formatRelative(g.last_used_at)}</span>}
                      </div>
                    </td>
                    <td>
                      {state === "active" && (
                        <Button size="sm" variant="danger-quiet" onClick={() => setRevoking(g)}>
                          {t("permissions.revoke")}
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {revoking && <RevokeDialog grant={revoking} onClose={() => setRevoking(null)} />}
    </Panel>
  );
}
