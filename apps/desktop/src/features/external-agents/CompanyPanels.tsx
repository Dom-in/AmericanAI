import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApplySelect, Button, EmptyState, ErrorState, Panel, Skeleton, Status, Switch } from "@/components/ui";
import type { EmployeeRow } from "@/lib/api";
import { AGENT_APPS, CHANGE_FILES } from "@/lib/api-extensions";
import { extAgentsApi, type ExtAgentRepo, type ExtAgentView } from "@/lib/api-ext-agents";
import { useCurrentCompany } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { allowAgentApps } from "./allow";
import { AllowFiles } from "./AllowFiles";
import { staffingOptions } from "./logic";

const ENGINE = "";

function RepoRow({ companyId, repo }: { companyId: string; repo: ExtAgentRepo }) {
  const client = useQueryClient();
  const trust = useMutation({
    mutationFn: (on: boolean) => extAgentsApi.setRepoTrusted(companyId, repo.repository_id, on),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.extAgents }),
    onError: (e: Error) => toast("error", t("externalAgents.trustFailed", { name: repo.name }), e.message),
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

function StaffRow({ row, agents, companyTools }: { row: EmployeeRow; agents: ExtAgentView[]; companyTools: string[] }) {
  const client = useQueryClient();
  const id = row.employee.id;
  const key = [...queryKeys.extAgents, "staffing", id];
  const current = useQuery({ queryKey: key, queryFn: () => extAgentsApi.staffing(id) });
  const set = useMutation({
    mutationFn: (agent: string) => extAgentsApi.setStaffing(id, agent === ENGINE ? null : agent),
    onSuccess: () => void client.invalidateQueries({ queryKey: key }),
    onError: (e: Error) => toast("error", t("externalAgents.staffFailed", { name: row.employee.name }), e.message),
  });
  const value = current.data ?? ENGINE;
  const companyAllows = companyTools.includes(AGENT_APPS);
  const companyChangesFiles = companyTools.includes(CHANGE_FILES);
  const mayChangeFiles = companyChangesFiles && row.employee.profile.tool_permissions.includes(CHANGE_FILES);
  const allowed = companyAllows && row.employee.profile.tool_permissions.includes(AGENT_APPS);
  const allow = useMutation({
    mutationFn: () => allowAgentApps(row.employee.company_id, id),
    onError: (e: Error) => toast("error", t("extensions.grantFailed"), e.message),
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
        {staffingOptions(agents, value).map((o) => (
          <option key={o.id} value={o.id}>
            {o.label}
          </option>
        ))}
      </ApplySelect>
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
              <StaffRow key={r.employee.id} row={r} agents={agents} companyTools={company.policy.allowed_tools} />
            ))}
          </ul>
        )}
      </Panel>
      <Panel title={t("externalAgents.repos")}>
        <p className="ext-agent-note">{t("externalAgents.reposNote")}</p>
        {repos.isPending ? (
          <Skeleton />
        ) : repos.isError ? (
          <ErrorState error={repos.error} onRetry={() => void repos.refetch()} />
        ) : repos.data.length === 0 ? (
          <EmptyState title={t("externalAgents.noRepos")} compact />
        ) : (
          <ul className="ext-agent-list">
            {repos.data.map((r) => (
              <RepoRow key={r.repository_id} companyId={companyId} repo={r} />
            ))}
          </ul>
        )}
      </Panel>
    </>
  );
}
