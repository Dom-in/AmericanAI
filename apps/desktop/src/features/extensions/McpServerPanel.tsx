import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plug, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, IconButton, Panel, Status, Switch } from "@/components/ui";
import { extensionsApi, type McpServerView, type McpTool, type TrustLevel } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { TOOL_APPROVAL, TRUST, nextStep } from "@/lib/extensions";
import { formatRelative } from "@/lib/format";
import { toast } from "@/lib/toast";

/** One server: where it stands for employees, what is left to do, and its tools. */
export function McpServerPanel({ view, onApprove }: { view: McpServerView; onApprove: () => void }) {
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
          <Switch label="Server on" checked={s.enabled} disabled={act.isPending} onChange={(on) => act.mutate({ run: () => extensionsApi.mcpUpdate(s.id, null, on), done: on ? `${s.name} switched on` : `${s.name} switched off`, failed: "The server was not changed" })} />
          <IconButton icon={Trash2} label="Remove server" onClick={() => setConfirm("remove")} />
        </>
      }
    >
      <div className="panel-body">
        <dl className="dl">
          <dt>{view.launch.required ? "Command" : "Address"}</dt>
          <dd className="mono selectable">{view.target}</dd>
          <dt>Grant</dt>
          <dd className="mono">{view.permission}</dd>
          <dt>Trust</dt>
          <dd>
            <select
              className="select select-inline"
              aria-label="Trust level"
              value={s.trust}
              disabled={act.isPending}
              onChange={(e) => {
                const trust = e.target.value as TrustLevel;
                act.mutate({ run: () => extensionsApi.mcpUpdate(s.id, trust, null), done: `Trust set to ${TRUST[trust].label.toLowerCase()}`, failed: "The trust level was not changed" });
              }}
            >
              {(Object.keys(TRUST) as TrustLevel[]).map((t) => (
                <option key={t} value={t}>
                  {TRUST[t].label}
                </option>
              ))}
            </select>{" "}
            <span className="muted">{TRUST[s.trust].help}</span>
          </dd>
          {view.launch.required && (
            <>
              <dt>Launch</dt>
              <dd>
                {view.launch.approved ? (
                  <span>Approved{view.launch.approved_at ? ` ${formatRelative(view.launch.approved_at)}` : ""}</span>
                ) : (
                  <Button size="sm" onClick={() => setConfirm("launch")}>
                    Review and approve the command
                  </Button>
                )}
              </dd>
            </>
          )}
          <dt>Employees</dt>
          <dd>
            {wf.state === "approved" ? <Badge tone="ok">Approved for employees</Badge> : wf.state === "tool_list_changed" ? <Badge tone="danger">Tool list changed: approval withdrawn</Badge> : <Badge>Not approved for employees</Badge>}
            {view.registered_at_start.length > 0 && <span className="muted"> · {view.registered_at_start.length} tools available to employees this session</span>}
            {wf.blockers.length > 0 && (
              <ul className="plain-list muted">
                {wf.blockers.map((b) => (
                  <li key={b}>Blocked: {b}</li>
                ))}
              </ul>
            )}
          </dd>
          <dt>Tool list</dt>
          <dd className="mono faint selectable">{wf.tool_list_hash}</dd>
          {s.last_error && (
            <>
              <dt>Last problem</dt>
              <dd className="selectable">{s.last_error}</dd>
            </>
          )}
        </dl>
        {step && <p className="tone-warn">Next: {step}</p>}
        <div className="row-actions">
          <Button size="sm" icon={RefreshCw} busy={act.isPending} disabled={view.launch.required && !view.launch.approved} onClick={() => act.mutate({ run: () => extensionsApi.mcpRefreshTools(s.id), done: "Tool list read", failed: "The server could not be reached" })}>
            Connect and read tools
          </Button>
          {wf.state !== "approved" ? (
            <Button size="sm" variant="primary" icon={Plug} disabled={s.trust === "untrusted" || !wf.tools.some((t) => t.usable)} onClick={onApprove}>
              Approve for employees
            </Button>
          ) : (
            <Button size="sm" variant="danger-quiet" onClick={() => setConfirm("revoke")}>
              Withdraw from employees
            </Button>
          )}
        </div>
      </div>
      {view.tools.length > 0 && (
        <ul className="fact-list">
          {view.tools.map((t) => (
            <ToolRow key={t.name} serverId={s.id} trust={s.trust} tool={t} busy={act.isPending} onChange={(run, done) => act.mutate({ run, done, failed: "The tool was not changed" })} />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={confirm === "launch"}
        onClose={() => setConfirm(null)}
        onConfirm={() => view.launch.spec_hash && act.mutate({ run: () => extensionsApi.mcpApproveLaunch(s.id, view.launch.spec_hash as string), done: "Launch command approved", failed: "The launch was not approved" })}
        title="Let AmericanAI run this program?"
        confirmLabel="Approve this command"
        danger
        busy={act.isPending}
      >
        <p>It runs on this computer with your Windows account's rights:</p>
        <p className="mono selectable">{view.launch.command}</p>
        {view.launch.env_names.length > 0 && <p className="muted">It is given these environment variables: {view.launch.env_names.join(", ")}.</p>}
        <p>Approve only a program you trust. If the command changes, it has to be approved again.</p>
      </ConfirmDialog>
      <ConfirmDialog open={confirm === "revoke"} onClose={() => setConfirm(null)} onConfirm={() => act.mutate({ run: () => extensionsApi.mcpRevokeForEmployees(s.id), done: "Withdrawn from employees", failed: "The approval was not withdrawn" })} title={`Stop employees using ${s.name}?`} confirmLabel="Withdraw" danger busy={act.isPending}>
        <p>Its tools stop being offered and calls are refused from now on. Grants stay but give nothing until you approve it again.</p>
      </ConfirmDialog>
      <ConfirmDialog open={confirm === "remove"} onClose={() => setConfirm(null)} onConfirm={() => act.mutate({ run: () => extensionsApi.mcpRemove(s.id), done: `${s.name} removed`, failed: "The server was not removed" })} title={`Remove ${s.name}?`} confirmLabel="Remove server" danger busy={act.isPending}>
        <p>It is stopped and its configuration and approvals are deleted. Its call history stays. This cannot be undone.</p>
      </ConfirmDialog>
    </Panel>
  );
}

function ToolRow({ serverId, trust, tool, busy, onChange }: { serverId: string; trust: TrustLevel; tool: McpTool; busy: boolean; onChange: (run: () => Promise<unknown>, done: string) => void }) {
  const a = TOOL_APPROVAL[tool.approval];
  const enabled = tool.policy.enabled && tool.approval === "approved";
  const alwaysHeld = trust === "untrusted" || tool.policy.risk === "critical";
  return (
    <li>
      <span>
        <span className="mono">{tool.exposed_name}</span> <Badge tone={a.tone}>{a.label}</Badge>
        {!tool.present && <Badge>No longer offered</Badge>}
        <br />
        <span className="muted selectable">The server says: {tool.description || "no description"}</span>
        {tool.approved_description && tool.approval === "definition_changed" && (
          <>
            <br />
            <span className="faint selectable">You approved: {tool.approved_description}</span>
          </>
        )}
        <br />
        <span className="faint">
          Server claims: {tool.hints.read_only === true ? "read-only" : tool.hints.read_only === false ? "changes things" : "nothing about changes"}
          {tool.hints.destructive ? " · destructive" : ""}
          {tool.hints.open_world ? " · reaches the internet" : ""} (unverified)
        </span>
        <br />
        <span className="faint">
          {tool.policy.requires_approval
            ? "Every employee call waits for your approval, under any company policy."
            : alwaysHeld
              ? `Every employee call waits for your approval anyway: ${trust === "untrusted" ? "the server is untrusted" : "the tool is critical"}.`
              : "Employee calls follow the company's approval policy."}
          {" "}Lifting this reaches employees after AmericanAI restarts; requiring it applies at once.
        </span>
      </span>
      <span className="row-actions">
        <Switch
          label="Ask me every time"
          checked={tool.policy.requires_approval}
          disabled={busy || !tool.present}
          onChange={(on) => onChange(() => extensionsApi.mcpSetToolApproval(serverId, tool.name, on), on ? `Calls of ${tool.exposed_name} now wait for you` : `${tool.exposed_name} follows the company's policy`)}
        />
        <Switch
          label="Enabled"
          checked={enabled}
          disabled={busy || !tool.present}
          onChange={(on) => onChange(() => extensionsApi.mcpSetTool(serverId, tool.name, on ? tool.definition_hash : null, on), on ? `${tool.exposed_name} approved and enabled` : `${tool.exposed_name} disabled`)}
        />
      </span>
    </li>
  );
}
