import { useQuery } from "@tanstack/react-query";
import { KeyRound } from "lucide-react";
import { useState } from "react";
import { List, ListRow } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Panel, Skeleton, Switch } from "@/components/ui";
import { Avatar, RiskMark } from "@/components/work";
import { CLOCK_SET_BACK, grantsApi, type Grant } from "@/lib/api-grants";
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
        <List label={t("permissions.grants")}>
          {sortGrants(list.data, now).map((g) => {
            const state = grantState(g, now);
            const name = nameOf(g.employee) ?? t("permissions.employee");
            return (
              <ListRow
                key={g.id}
                className="grant"
                to={`/employees/${g.employee}`}
                dim={state !== "active"}
                leading={<Avatar id={g.employee} name={name} size="lg" />}
                title={
                  <span className="grant-title">
                    <strong>{name}</strong> <span>{g.summary}</span>
                  </span>
                }
                meta={
                  <>
                    {g.kind === "day" ? t("unasked.kindDay") : t(`permissions.kind.${g.kind}`)} · {plural("permissions.uses", g.use_count)}
                    {g.last_used_at && ` · ${formatRelative(g.last_used_at)}`} · <span className="mono">{g.tool}</span> · {humanize(g.action)}
                  </>
                }
                trailing={
                  <>
                    <RiskMark risk={g.max_risk} />
                    <span className="grant-state">
                      <Badge tone={GRANT_TONE[state]}>{t(`permissions.state.${state}`)}</Badge>
                      <span className="faint">{state === "revoked" && g.revoked_at ? t("permissions.revokedWhen", { when: formatRelative(g.revoked_at) }) : t("permissions.expires", { when: formatDateTime(g.expires_at) })}</span>
                      {g.revoke_reason === CLOCK_SET_BACK && <span className="faint">{t("unasked.clockSetBack")}</span>}
                    </span>
                  </>
                }
                actions={
                  state === "active" ? (
                    <Button size="sm" variant="danger-quiet" onClick={() => setRevoking(g)}>
                      {t("permissions.revoke")}
                    </Button>
                  ) : undefined
                }
              />
            );
          })}
        </List>
      )}
      {revoking && <RevokeDialog grant={revoking} onClose={() => setRevoking(null)} />}
    </Panel>
  );
}
