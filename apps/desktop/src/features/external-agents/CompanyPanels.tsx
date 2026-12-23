import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApplySelect, Button, ErrorState, Panel, Skeleton, Status, Switch } from "@/components/ui";
import type { EmployeeRow } from "@/lib/api";
import { AGENT_APPS, CHANGE_FILES } from "@/lib/api-extensions";
import { extAgentsApi, type ExtAgentRepo, type ExtAgentView } from "@/lib/api-ext-agents";
import { useCurrentCompany } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { bossAppApi } from "@/lib/api-staffing";
import { bossAppOptions } from "@/features/company-wizard/bossApps";
import { allowAgentApps } from "./allow";
import { AllowFiles } from "./AllowFiles";
import { staffingOptions } from "./logic";

const ENGINE = "";

function RepoRow({ companyId, repo }: { companyId: string; repo: ExtAgentRepo }) {
  const client = useQueryClient();
  const trust = useMutation({
    mutationFn: (on: boolean) => extAgentsApi.setRepoTrusted(companyId, repo.repository_id, on),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.extAgents }),
    onError: (e: Error) => toast("error", t("externalAgents.trustFailed", { name: repo.name }), e),
  });
  return (
    <li className="ext-agent">
      <div className="ext-agent-head">
        <strong>{repo.name}</strong>
        {!repo.has_local_clone && <Status tone="warn">{t("externalAgents.noClone")}</Status>}
      </div>
      <div className="ext-agent-actions">
        <Switch checked={repo.trusted} onChange={(on) => trust.mutate(on)} label={t("externalAgents.trustConfig")} disabled={trust.isPending} />
      </div>
    </li>
  );
}

/** Apps that can never be the boss (whatever their state), by agent id, with the reason. */
type OffForBoss = ReadonlyMap<string, string>;

function StaffRow({ row, agents, companyTools, offForBoss }: { row: EmployeeRow; agents: ExtAgentView[]; companyTools: string[]; offForBoss: OffForBoss }) {
  const client = useQueryClient();
  const id = row.employee.id;
  const key = [...queryKeys.extAgents, "staffing", id];
  const current = useQuery({ queryKey: key, queryFn: () => extAgentsApi.staffing(id) });
  const set = useMutation({
    mutationFn: (agent: string) => extAgentsApi.setStaffing(id, agent === ENGINE ? null : agent),
    onSuccess: () => void client.invalidateQueries({ queryKey: key }),
    onError: (e: Error) => toast("error", t("externalAgents.staffFailed", { name: row.employee.name }), e),
  });
  const value = current.data ?? ENGINE;
  const isBoss = row.employee.role_kind === "ceo";
  const companyAllows = companyTools.includes(AGENT_APPS);
  const companyChangesFiles = companyTools.includes(CHANGE_FILES);
  const mayChangeFiles = companyChangesFiles && row.employee.profile.tool_permissions.includes(CHANGE_FILES);
  const allowed = companyAllows && row.employee.profile.tool_permissions.includes(AGENT_APPS);
  const allow = useMutation({
    mutationFn: () => allowAgentApps(row.employee.company_id, id),
    onError: (e: Error) => toast("error", t("extensions.grantFailed"), e),
    onSettled: () => {
      for (const queryKey of [queryKeys.org, queryKeys.extensions, queryKeys.extAgents]) void client.invalidateQueries({ queryKey });
    },
  });
  return (
    <li className="ext-agent">
      <div className="ext-agent-head">
        <strong>{row.employee.name}</strong>
        <span className="muted">{row.employee.title}</span>
      </div>
      <ApplySelect className="select" value={value} onApply={(v) => set.mutate(v)} label={t("externalAgents.worksThrough", { name: row.employee.name })} busy={set.isPending} disabled={current.isPending}>
        <option value={ENGINE}>{t("externalAgents.engine")}</option>
        {staffingOptions(agents, value, isBoss).map((o) => {
          const off = isBoss && offForBoss.has(o.id) && o.id !== value;
          return (
            <option key={o.id} value={o.id} disabled={off}>
              {off ? t("bossApp.optionOff", { name: o.label }) : o.label}
            </option>
          );
        })}
      </ApplySelect>
      {isBoss && offForBoss.size > 0 && (
        <div className="ext-agent-note">
          <p className="boss-why-off-title">{t("bossApp.whyOff")}</p>
          <ul className="boss-why-off">
            {[...offForBoss].map(([id, reason]) => (
              <li key={id}>{reason}</li>
            ))}
          </ul>
        </div>
      )}
      {value !== ENGINE && !allowed && (
        <div className="ext-agent-allow">
          <p className="ext-agent-note">{t(companyAllows ? "externalAgents.notYetAllowed" : "externalAgents.notYetAllowedCompany", { name: row.employee.name })}</p>
          <Button size="sm" variant="primary" onClick={() => allow.mutate()} busy={allow.isPending}>
            {t("externalAgents.allow", { name: row.employee.name })}
          </Button>
        </div>
      )}
      {value !== ENGINE && allowed && !mayChangeFiles && (
        <div className="ext-agent-allow">
          <p className="ext-agent-note">{t(companyChangesFiles ? "externalAgents.filesNotAllowed" : "externalAgents.filesNotAllowedCompany", { name: row.employee.name })}</p>
          <AllowFiles employeeId={id} name={row.employee.name} />
        </div>
      )}
    </li>
  );
}

/** Repository trust and who works through an external agent, for the current company. */
export function CompanyPanels({ agents }: { agents: ExtAgentView[] }) {
  const { company } = useCurrentCompany();
  const companyId = company?.id ?? null;
  const repos = useQuery({
    queryKey: [...queryKeys.extAgents, "repos", companyId],
    queryFn: () => extAgentsApi.repos(companyId as string),
    enabled: !!companyId,
  });
  const org = useOrgView(companyId);
  const bossApps = useQuery({ queryKey: [...queryKeys.extAgents, "boss-apps"], queryFn: () => bossAppApi.choices() });
  // Only what the backend refuses for a boss whatever the app's state: no headless mode, no answers by itself.
  const offForBoss: OffForBoss = new Map(
    bossAppOptions(bossApps.data ?? [])
      .filter((o) => o.choice.block === "terminal_only" || o.choice.block === "no_chat")
      .map((o) => [o.choice.agent_id, o.reason ?? ""]),
  );
  if (!company || !companyId) return null;
  return (
    <>
      <Panel title={t("externalAgents.staffing")}>
        <p className="ext-agent-note">{t("externalAgents.staffingNote")}</p>
        {org.isPending ? (
          <Skeleton />
        ) : org.isError ? (
          <ErrorState error={org.error} onRetry={() => void org.refetch()} />
        ) : (
          <ul className="ext-agent-list">
            {org.data.employees.map((r) => (
              <StaffRow key={r.employee.id} row={r} agents={agents} companyTools={company.policy.allowed_tools} offForBoss={offForBoss} />
            ))}
          </ul>
        )}
      </Panel>
      {/* Nothing to trust without a repository, and nobody needs one. */}
      {repos.data?.length !== 0 && <Panel title={t("externalAgents.repos")}>
        <p className="ext-agent-note">{t("externalAgents.reposNote")}</p>
        {repos.isPending ? (
          <Skeleton />
        ) : repos.isError ? (
          <ErrorState error={repos.error} onRetry={() => void repos.refetch()} />
        ) : (
          <ul className="ext-agent-list">
            {repos.data.map((r) => (
              <RepoRow key={r.repository_id} companyId={companyId} repo={r} />
            ))}
          </ul>
        )}
      </Panel>}
    </>
  );
}
