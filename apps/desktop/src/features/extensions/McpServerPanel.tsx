import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plug, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, IconButton, Panel, Status, Switch } from "@/components/ui";
import { extensionsApi, type McpServerView, type McpTool, type TrustLevel } from "@/lib/api-extensions";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { queryKeys } from "@/lib/events";
import { TOOL_APPROVAL, TRUST, nextStep } from "@/lib/extensions";
import { formatRelative } from "@/lib/format";
import { toast } from "@/lib/toast";
import { plural, useT } from "@/lib/i18n";
import { McpSignIn } from "../mcp-sign-in/McpSignIn";
import "./extensions.css";

/** One server: where it stands for employees, what is left to do, and its tools. */
export function McpServerPanel({ view, onApprove }: { view: McpServerView; onApprove: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const s = view.server;
  const [confirm, setConfirm] = useState<"launch" | "remove" | "revoke" | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const act = useMutation({
    mutationFn: ({ run }: { run: () => Promise<unknown>; done: string; failed: string }) => run(),
    onSuccess: (_r, { done }) => {
      refresh();
      setConfirm(null);
      toast("success", done);
    },
    onError: (err, { failed }) => {
      setConfirm(null);
      toast("error", failed, err.message);
    },
  });
  const step = nextStep(view);
  const wf = view.workforce;

  return (
    <Panel
      title={
        <>
          {s.name} <Status tone={TRUST[s.trust].tone}>{TRUST[s.trust].label}</Status>
        </>
      }
      flush
      actions={
        <>
          <Switch label={t("extensions.serverOn")} checked={s.enabled} disabled={act.isPending} onChange={(on) => act.mutate({ run: () => extensionsApi.mcpUpdate(s.id, null, on), done: t(on ? "extensions.switchedOn" : "extensions.switchedOff", { name: s.name }), failed: t("extensions.serverNotChanged") })} />
          <IconButton icon={Trash2} label={t("extensions.removeServer")} onClick={() => setConfirm("remove")} />
        </>
      }
    >
      <div className="panel-body">
        {step && <p className="tone-warn server-next">{t("extensions.next", { step })}</p>}
        <dl className="dl">
          <dt>{t("extensions.trust")}</dt>
          <dd>
            <select
              className="select select-inline"
              aria-label={t("extensions.trustLevel")}
              value={s.trust}
              disabled={act.isPending}
              onChange={(e) => {
                const trust = e.target.value as TrustLevel;
                act.mutate({ run: () => extensionsApi.mcpUpdate(s.id, trust, null), done: t("extensions.trustSet", { level: TRUST[trust].label.toLowerCase() }), failed: t("extensions.trustNotChanged") });
              }}
            >
              {(Object.keys(TRUST) as TrustLevel[]).map((level) => (
                <option key={level} value={level}>
                  {TRUST[level].label}
                </option>
              ))}
            </select>{" "}
            <span className="muted">{TRUST[s.trust].help}</span>
          </dd>
          <dt>{t("extensions.online")}</dt>
          <dd>
            <Switch label={t("extensions.thisPcOnly")} checked={s.this_pc_only} disabled={act.isPending} onChange={(on) => act.mutate({ run: () => extensionsApi.mcpUpdate(s.id, null, null, on), done: t(on ? "extensions.thisPcOnlySet" : "extensions.thisPcOnlyCleared", { name: s.name }), failed: t("extensions.serverNotChanged") })} />{" "}
            <span className="muted">{t("extensions.thisPcOnlyHelp")}</span>
          </dd>
          {view.launch.required && (
            <>
              <dt>{t("extensions.launch")}</dt>
              <dd>
                {view.launch.approved ? (
                  <span>{view.launch.approved_at ? t("extensions.approvedAt", { when: formatRelative(view.launch.approved_at) }) : t("extensions.approved")}</span>
                ) : (
                  <Button size="sm" onClick={() => setConfirm("launch")}>
                    {t("extensions.reviewCommand")}
                  </Button>
                )}
              </dd>
            </>
          )}
          <dt>{t("extensions.employees")}</dt>
          <dd>
            {wf.state === "approved" ? <Badge tone="ok">{t("extensions.wfApproved")}</Badge> : wf.state === "tool_list_changed" ? <Badge tone="danger">{t("extensions.wfChanged")}</Badge> : <Badge>{t("extensions.wfNot")}</Badge>}
            {view.registered_at_start.length > 0 && <span className="muted"> · {plural("extensions.toolsThisSession", view.registered_at_start.length)}</span>}
            {wf.blockers.length > 0 && (
              <ul className="plain-list muted">
                {wf.blockers.map((b) => (
                  <li key={b}>{t("extensions.blocked", { reason: b })}</li>
                ))}
              </ul>
            )}
          </dd>
          {s.last_error && (
            <>
              <dt>{t("extensions.lastProblem")}</dt>
              <dd className="selectable">{s.last_error}</dd>
            </>
          )}
        </dl>
        <McpSignIn serverId={s.id} serverName={s.name} signIn={view.sign_in} canSignIn={view.can_sign_in} onChanged={refresh} />
        <div className="server-actions">
          <Button size="sm" icon={RefreshCw} busy={act.isPending} why={view.launch.required && !view.launch.approved && t("whyOff.above")} onClick={() => act.mutate({ run: () => extensionsApi.mcpRefreshTools(s.id), done: t("extensions.toolListRead"), failed: t("extensions.unreachable") })}>
            {t("extensions.connectRead")}
          </Button>
          {wf.state !== "approved" ? (
            <Button size="sm" variant="primary" icon={Plug} why={(s.trust === "untrusted" || !wf.tools.some((tool) => tool.usable)) && t("whyOff.trustApp")} onClick={onApprove}>
              {t("extensions.approveForEmployees")}
            </Button>
          ) : (
            <Button size="sm" variant="danger-quiet" onClick={() => setConfirm("revoke")}>
              {t("extensions.withdrawFromEmployees")}
            </Button>
          )}
        </div>
        <MoreOptions label={t("extensions.serverDetails")}>
          <dl className="dl">
            <dt>{view.launch.required ? t("extensions.command") : t("extensions.address")}</dt>
            <dd className="mono selectable">{view.target}</dd>
            <dt>{t("extensions.grant")}</dt>
            <dd className="mono">{view.permission}</dd>
            <dt>{t("extensions.toolList")}</dt>
            <dd className="mono faint selectable">{wf.tool_list_hash}</dd>
          </dl>
        </MoreOptions>
      </div>
      {view.tools.length > 0 && (
        <ul className="fact-list">
          {view.tools.map((tool) => (
            <ToolRow key={tool.name} serverId={s.id} trust={s.trust} tool={tool} busy={act.isPending} onChange={(run, done) => act.mutate({ run, done, failed: t("extensions.toolNotChanged") })} />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={confirm === "launch"}
        onClose={() => setConfirm(null)}
        onConfirm={() => view.launch.spec_hash && act.mutate({ run: () => extensionsApi.mcpApproveLaunch(s.id, view.launch.spec_hash as string), done: t("extensions.launchApproved"), failed: t("extensions.launchNotApproved") })}
        title={t("extensions.launchTitle")}
        confirmLabel={t("extensions.approveCommand")}
        danger
        busy={act.isPending}
      >
        <p>{t("extensions.runsWithRights")}</p>
        <p className="mono selectable">{view.launch.command}</p>
        {view.launch.env_names.length > 0 && <p className="muted">{t("extensions.envVars", { names: view.launch.env_names.join(", ") })}</p>}
        <p>{t("extensions.approveOnlyTrusted")}</p>
      </ConfirmDialog>
      <ConfirmDialog open={confirm === "revoke"} onClose={() => setConfirm(null)} onConfirm={() => act.mutate({ run: () => extensionsApi.mcpRevokeForEmployees(s.id), done: t("extensions.withdrawn"), failed: t("extensions.withdrawFailed") })} title={t("extensions.revokeTitle", { name: s.name })} confirmLabel={t("extensions.withdraw")} danger busy={act.isPending}>
        <p>{t("extensions.revokeBody")}</p>
      </ConfirmDialog>
      <ConfirmDialog open={confirm === "remove"} onClose={() => setConfirm(null)} onConfirm={() => act.mutate({ run: () => extensionsApi.mcpRemove(s.id), done: t("extensions.removed", { name: s.name }), failed: t("extensions.removeFailed") })} title={t("extensions.removeTitle", { name: s.name })} confirmLabel={t("extensions.removeServer")} danger busy={act.isPending}>
        <p>{t("extensions.removeBody")}</p>
      </ConfirmDialog>
    </Panel>
  );
}

function ToolRow({ serverId, trust, tool, busy, onChange }: { serverId: string; trust: TrustLevel; tool: McpTool; busy: boolean; onChange: (run: () => Promise<unknown>, done: string) => void }) {
  const t = useT();
  const a = TOOL_APPROVAL[tool.approval];
  const enabled = tool.policy.enabled && tool.approval === "approved";
  const alwaysHeld = trust === "untrusted" || tool.policy.risk === "critical";
  const claims = [
    tool.hints.read_only === true ? t("extensions.claimReadOnly") : tool.hints.read_only === false ? t("extensions.claimChanges") : t("extensions.claimNothing"),
    ...(tool.hints.destructive ? [t("extensions.claimDestructive")] : []),
    ...(tool.hints.open_world ? [t("extensions.claimInternet")] : []),
  ];
  return (
    <li>
      <span>
        <span className="mono">{tool.exposed_name}</span> <Badge tone={a.tone}>{a.label}</Badge>
        {!tool.present && <Badge>{t("extensions.noLongerOffered")}</Badge>}
        <br />
        <span className="muted selectable">{t("extensions.serverSays", { text: tool.description || t("extensions.noDescription") })}</span>
        {tool.approved_description && tool.approval === "definition_changed" && (
          <>
            <br />
            <span className="faint selectable">{t("extensions.youApproved", { text: tool.approved_description })}</span>
          </>
        )}
        <br />
        <span className="faint">
          {t("extensions.serverClaims", { claims: claims.join(" · ") })}
        </span>
        <br />
        <span className="faint">
          {tool.policy.requires_approval
            ? t("extensions.everyEmployeeCallWaits")
            : alwaysHeld
              ? t(trust === "untrusted" ? "extensions.waitsUntrusted" : "extensions.waitsCritical")
              : t("extensions.followsPolicy")}{" "}
          {t("extensions.liftingNote")}
        </span>
      </span>
      <span className="row-actions">
        <Switch
          label={t("extensions.askEveryTime")}
          checked={tool.policy.requires_approval}
          disabled={busy || !tool.present}
          onChange={(on) => onChange(() => extensionsApi.mcpSetToolApproval(serverId, tool.name, on), t(on ? "extensions.callsWait" : "extensions.followsCompany", { tool: tool.exposed_name }))}
        />
        <Switch
          label={t("extensions.enabled")}
          checked={enabled}
          disabled={busy || !tool.present}
          onChange={(on) => onChange(() => extensionsApi.mcpSetTool(serverId, tool.name, on ? tool.definition_hash : null, on), t(on ? "extensions.toolEnabled" : "extensions.toolDisabled", { tool: tool.exposed_name }))}
        />
      </span>
    </li>
  );
}
