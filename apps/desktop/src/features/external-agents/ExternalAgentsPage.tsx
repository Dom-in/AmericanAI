import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCw, TerminalSquare } from "lucide-react";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status, Switch } from "@/components/ui";
import { extAgentsApi, type ExtAgentView, type ExtApproval } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { usageLines, usageSeen } from "@/lib/ext-usage";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useSessionState } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { mayManageAgents } from "./acp-spec";
import { AddAcpAgent } from "./AddAcpAgent";
import { CompanyPanels } from "./CompanyPanels";
import { Link } from "react-router";
import { appName, canSignIn, connectionText } from "./logic";
import "./external-agents.css";

function AgentRow({ agent, canManage }: { agent: ExtAgentView; canManage: boolean }) {
  const client = useQueryClient();
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extAgents });
  const name = appName(agent.spec.display_name);
  const fail = (title: string) => (e: Error) => toast("error", title, e.message);
  const add = useMutation({ mutationFn: () => extAgentsApi.save(agent.spec), onSuccess: refresh, onError: fail(t("externalAgents.addFailed", { name })) });
  const enable = useMutation({ mutationFn: (on: boolean) => extAgentsApi.setEnabled(agent.spec.id, on), onSuccess: refresh, onError: fail(t("externalAgents.changeFailed", { name })) });
  const remove = useMutation({ mutationFn: () => extAgentsApi.remove(agent.spec.id), onSuccess: refresh, onError: fail(t("externalAgents.changeFailed", { name })) });
  const login = useMutation({
    mutationFn: () => extAgentsApi.openLogin(agent.spec.id),
    onSuccess: (w) => toast("info", t("externalAgents.loginOpened", { name }), w.instructions || t("externalAgents.loginThenCheck")),
    onError: fail(t("externalAgents.loginFailed", { name })),
  });
  const conn = connectionText(agent.connection);
  const d = agent.detection;
  return (
    <li className="ext-agent">
      <div className="ext-agent-head">
        <strong>{name}</strong>
        <Status tone={agent.access === "account" ? "accent" : "neutral"}>{agent.access === "account" ? t("externalAgents.accessAccount") : t("externalAgents.accessKey")}</Status>
        <Status tone={conn.tone}>{conn.label}</Status>
      </div>
      <dl className="ext-agent-facts">
        <dt>{t("externalAgents.installed")}</dt>
        <dd>{d.installed ? (d.version ?? t("externalAgents.versionUnknown")) : t("externalAgents.notInstalled")}</dd>
        {/* "Not installed" is said above already. */}
        {d.installed && d.problem && (
          <>
            <dt>{t("externalAgents.problem")}</dt>
            <dd>{d.problem}</dd>
          </>
        )}
        {conn.detail && (
          <>
            <dt>{t("externalAgents.why")}</dt>
            <dd>{conn.detail}</dd>
          </>
        )}
        <dt>{t("externalAgents.files")}</dt>
        <dd>{t(`externalAgents.files_${agent.file_work}`)}</dd>
        <dt>{t("externalAgents.quota")}</dt>
        <dd>{usageLines(agent.usage).join("; ") || t("externalAgents.quotaNotReported")}{usageSeen(agent.usage) && <span className="muted"> ({usageSeen(agent.usage)})</span>}</dd>
        {/* For the built-in apps this names a file of the project's own notes, which means nothing here. */}
        {/^https:/.test(agent.spec.auth.terms_source) && (
          <>
            <dt>{t("externalAgents.terms")}</dt>
            <dd>{agent.spec.auth.terms_source}</dd>
          </>
        )}
      </dl>
      {agent.warnings.map((w) => (
        <p key={w} className="ext-agent-warning">
          {/* aai-extagent spec.rs API_KEY_EXPOSURE_WARNING */}
          {w.startsWith("In API-key mode the key is in the CLI's environment.") ? t("externalAgents.keyExposure") : w}
        </p>
      ))}
      {!d.installed && <p className="ext-agent-note">{t("externalAgents.installYourself")}</p>}
      {agent.one_account && <p className="ext-agent-note">{t("externalAgents.oneAccount")}</p>}
      {agent.spec.account_of && (
        <p className="ext-agent-note">
          <Link to="/connections" className="link-btn">
            {t("externalAgents.manageAccount")}
          </Link>
        </p>
      )}
      <div className="ext-agent-actions">
        {!canManage ? null : agent.saved ? (
          <>
            <Switch checked={agent.enabled} onChange={(on) => enable.mutate(on)} label={t("externalAgents.enabled")} disabled={enable.isPending} />
            {!agent.spec.account_of && (
              <Button size="sm" variant="ghost" onClick={() => remove.mutate()} busy={remove.isPending}>
                {t("externalAgents.remove")}
              </Button>
            )}
          </>
        ) : (
          <Button size="sm" onClick={() => add.mutate()} busy={add.isPending} why={agent.connection.state === "not_allowed_by_vendor_terms" && t("whyOff.vendorTerms")}>
            {t("externalAgents.add")}
          </Button>
        )}
        {canSignIn(agent) && (
          <Button size="sm" icon={TerminalSquare} onClick={() => login.mutate()} busy={login.isPending}>
            {t("externalAgents.signIn")}
          </Button>
        )}
      </div>
    </li>
  );
}

function ApprovalRow({ approval }: { approval: ExtApproval }) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (approve: boolean) => extAgentsApi.decide(approval.id, approve),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.extAgents }),
    onError: (e: Error) => toast("error", t("externalAgents.decideFailed"), e.message),
  });
  return (
    <li className="ext-agent">
      <div className="ext-agent-head">
        <strong>{approval.spec_id}</strong>
        <span className="muted">{formatRelative(approval.created_at)}</span>
      </div>
      <p>{approval.reason}</p>
      <div className="ext-agent-actions">
        <Button size="sm" variant="primary" onClick={() => decide.mutate(true)} busy={decide.isPending && decide.variables === true}>
          {t("externalAgents.approve")}
        </Button>
        <Button size="sm" onClick={() => decide.mutate(false)} busy={decide.isPending && decide.variables === false}>
          {t("externalAgents.reject")}
        </Button>
      </div>
    </li>
  );
}

export function ExternalAgentsPage() {
  const client = useQueryClient();
  const agents = useQuery({ queryKey: queryKeys.extAgents, queryFn: extAgentsApi.list });
  const approvals = useQuery({ queryKey: [...queryKeys.extAgents, "approvals"], queryFn: extAgentsApi.approvals });
  const recheck = () => void client.invalidateQueries({ queryKey: queryKeys.extAgents });
  const canManage = mayManageAgents(useSessionState().data?.user?.role);
  return (
    <Page
      title={t("externalAgents.title")}
      description={t("externalAgents.description")}
      actions={
        <Button icon={RotateCw} onClick={recheck} busy={agents.isFetching}>
          {t("externalAgents.checkAgain")}
        </Button>
      }
    >
      {(approvals.data?.length ?? 0) > 0 && (
        <Panel title={t("externalAgents.waiting")}>
          <ul className="ext-agent-list">
            {approvals.data?.map((a) => <ApprovalRow key={a.id} approval={a} />)}
          </ul>
        </Panel>
      )}
      <Panel title={t("externalAgents.agents")}>
        {agents.isPending ? (
          <Skeleton />
        ) : agents.isError ? (
          <ErrorState error={agents.error} onRetry={recheck} />
        ) : agents.data.length === 0 ? (
          <EmptyState title={t("externalAgents.none")} />
        ) : (
          <ul className="ext-agent-list">
            {agents.data.map((a) => (
              <AgentRow key={a.spec.id} agent={a} canManage={canManage} />
            ))}
          </ul>
        )}
      </Panel>
      {agents.data && canManage && <AddAcpAgent agents={agents.data} />}
      {agents.data && <CompanyPanels agents={agents.data} />}
    </Page>
  );
}
