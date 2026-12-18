import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { Badge, EmptyState, ErrorState, Panel, Skeleton, Switch } from "@/components/ui";
import { extensionsApi, type ExtensionGrant } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { useExtensionGrants } from "@/lib/queries";
import { toast } from "@/lib/toast";

/**
 * MCP servers and skills the company allows, or (with an employee) the
 * employee holds. Both are needed: a grant the company does not allow gives
 * the employee nothing.
 */
export function ExtensionGrantsPanel({ companyId, employeeId, name }: { companyId: string; employeeId?: string; name: string }) {
  const client = useQueryClient();
  const grants = useExtensionGrants(companyId, employeeId ?? null);
  const set = useMutation({
    mutationFn: ({ g, on }: { g: ExtensionGrant; on: boolean }) => extensionsApi.setGrant(companyId, employeeId ?? null, g.tool, on),
    onSuccess: (_r, { g, on }) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", on ? `${g.label} granted to ${name}` : `${g.label} withdrawn from ${name}`);
    },
    onError: (err) => toast("error", "The grant was not changed", err.message),
  });
  return (
    <Panel title="MCP servers and skills" flush>
      <div className="panel-body">
        <p className="muted">
          {employeeId
            ? `What ${name} may use from MCP servers and skills. The company must allow it too. MCP tools also need the server approved for employees, and reach ${name} after AmericanAI restarts.`
            : `What employees of ${name} may be given. Each employee also needs the grant themselves.`}{" "}
          Manage servers on <Link to="/mcp" className="link-btn">MCP servers</Link> and packages on <Link to="/skills" className="link-btn">Skills</Link>.
        </p>
      </div>
      {grants.error && <ErrorState compact error={grants.error} title="Grants could not be loaded" onRetry={() => void grants.refetch()} />}
      {grants.isPending && (
        <div className="panel-body">
          <Skeleton lines={2} />
        </div>
      )}
      {grants.data && grants.data.length === 0 && <EmptyState compact title="No MCP servers or skills to grant" />}
      {grants.data && grants.data.length > 0 && (
        <ul className="fact-list">
          {grants.data.map((g) => {
            const on = employeeId ? g.employee_has === true : g.company_allows;
            const blocked = employeeId !== undefined && !g.company_allows && !on;
            return (
              <li key={g.tool}>
                <span>
                  {g.label} <Badge>{g.kind === "mcp" ? "MCP" : "Skill"}</Badge>
                  {!g.known && <Badge tone="warn">No longer installed</Badge>}
                  <br />
                  <span className="mono faint">{g.tool}</span>
                  {employeeId && on && !g.company_allows && <span className="tone-warn"> · the company does not allow it, so it gives nothing</span>}
                  {blocked && <span className="faint"> · allow it for the company first</span>}
                </span>
                <Switch label={`${g.label} for ${name}`} compact checked={on} disabled={set.isPending || blocked || (!g.known && !on)} onChange={(v) => set.mutate({ g, on: v })} />
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}
