/**
 * On the boss's page: whether the boss uses the agents in AI accounts (its fallback chain) or works
 * in a coding app signed in with the owner's own account. The same list as the "New company"
 * wizard: apps that cannot be the boss stay listed, switched off, with the reason. Only the owner
 * can change it; the backend checks that and records it.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApplySelect, ErrorState, Panel, Skeleton } from "@/components/ui";
import { bossAppApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { bossAppOptions } from "./bossApps";

const ENGINE = "";

export function BossAppPanel({ companyId, employeeId, name }: { companyId: string; employeeId: string; name: string }) {
  const t = useT();
  const client = useQueryClient();
  const choices = useQuery({ queryKey: [...queryKeys.extAgents, "boss-apps"], queryFn: () => bossAppApi.choices() });
  const currentKey = [...queryKeys.extAgents, "boss-app", employeeId];
  const current = useQuery({ queryKey: currentKey, queryFn: () => bossAppApi.of(employeeId) });
  const set = useMutation({
    mutationFn: (agent: string) => bossAppApi.set(companyId, agent === ENGINE ? null : agent),
    onError: (e: Error) => toast("error", t("bossApp.setFailed"), e),
    onSettled: () => {
      for (const queryKey of [queryKeys.extAgents, queryKeys.org, queryKeys.extensions, queryKeys.staffing]) void client.invalidateQueries({ queryKey });
    },
  });
  if (choices.isPending || current.isPending) return <Skeleton lines={2} />;
  if (choices.isError) return <ErrorState compact error={choices.error} title={t("bossApp.loadError")} onRetry={() => void choices.refetch()} />;
  if (current.isError) return <ErrorState compact error={current.error} onRetry={() => void current.refetch()} />;
  const options = bossAppOptions(choices.data);
  // Nothing to choose from: no coding app is connected.
  if (options.length === 0 && !current.data) return null;
  const value = current.data ?? ENGINE;
  const chosen = options.find((o) => o.choice.agent_id === value) ?? null;
  const off = options.filter((o) => !o.selectable);
  return (
    <Panel title={t("bossApp.panelTitle")}>
      <p className="muted">{t("bossApp.panelNote")}</p>
      <ApplySelect className="select" value={value} onApply={(v) => set.mutate(v)} label={t("bossApp.chooseLabel", { name })} busy={set.isPending}>
        <option value={ENGINE}>{t("bossApp.engine")}</option>
        {options.map((o) => (
          <option key={o.choice.agent_id} value={o.choice.agent_id} disabled={!o.selectable && o.choice.agent_id !== value}>
            {o.selectable ? `${o.choice.label} · ${o.cost}` : t("bossApp.optionOff", { name: o.choice.label })}
          </option>
        ))}
      </ApplySelect>
      {off.length > 0 && (
        <>
          <p className="muted">{t("bossApp.whyOff")}</p>
          <ul>
            {off.map((o) => (
              <li key={o.choice.agent_id} className="muted">
                {o.reason}
              </li>
            ))}
          </ul>
        </>
      )}
      {chosen && (
        <>
          <p className="muted">{t("bossApp.noChain", { app: chosen.choice.app })}</p>
          <p>
            <strong>{t("bossApp.limitsTitle")}</strong>
          </p>
          <p className="muted">{t("bossApp.limitsBody")}</p>
        </>
      )}
    </Panel>
  );
}
