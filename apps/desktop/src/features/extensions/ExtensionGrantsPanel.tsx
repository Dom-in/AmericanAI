import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { Badge, EmptyState, ErrorState, Panel, Skeleton, Switch } from "@/components/ui";
import type { ExtensionGrant } from "@/lib/api-extensions";
import { useWithoutEffect } from "@/features/permissions/WithoutEffect";
import { useExtensionGrants } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { failText } from "@/components/LoadProblem";
import { rich } from "@/components/RichText";
import { useT } from "@/lib/i18n";
import { grantSwitch } from "./grantSwitch";

/**
 * The agent apps on this PC, MCP servers and skills the company allows, or (with an employee) the
 * employee holds. Both are needed: a grant the company does not allow gives
 * the employee nothing.
 */
export function ExtensionGrantsPanel({ companyId, employeeId, name }: { companyId: string; employeeId?: string; name: string }) {
  const t = useT();
  const client = useQueryClient();
  const grants = useExtensionGrants(companyId, employeeId ?? null);
  const labelOf = (g: ExtensionGrant) => (g.kind === "agent_apps" ? t("extensions.agentApps") : g.label);
  const along = useWithoutEffect(employeeId, name);
  const set = useMutation({
    ...grantSwitch(client, companyId, employeeId ?? null, along.named),
    onSuccess: (_r, { g, on }) => {
      toast("success", on ? t("extensions.grantedToast", { label: labelOf(g), name }) : t("extensions.withdrawnToast", { label: labelOf(g), name }), !on && g.kind === "agent_apps" ? t("extensions.withdrawnApps") : undefined);
    },
    onError: (err) => toast("error", t("extensions.grantFailed"), failText(err)),
  });
  const mcpLink = (
    <Link to="/mcp" className="link-btn">
      {t("extensions.mcpTitle")}
    </Link>
  );
  const skillsLink = (
    <Link to="/skills" className="link-btn">
      {t("extensions.skillsTitle")}
    </Link>
  );
  return (
    <Panel title={t("extensions.grantsTitle")} flush>
      <div className="panel-body">
        <p className="muted">
          {employeeId
            ? t("extensions.grantsEmployee", { name })
            : t("extensions.grantsCompany", { name })}{" "}
          {rich(t("extensions.manageLinks"), { mcp: mcpLink, skills: skillsLink })}
        </p>
        {along.note}
      </div>
      {grants.error && <ErrorState compact error={grants.error} title={t("extensions.grantsLoadFailed")} onRetry={() => void grants.refetch()} />}
      {grants.isPending && (
        <div className="panel-body">
          <Skeleton lines={2} />
        </div>
      )}
      {grants.data && grants.data.length === 0 && <EmptyState compact title={t("extensions.noGrants")} />}
      {grants.data && grants.data.length > 0 && (
        <ul className="fact-list">
          {grants.data.map((g) => {
            const on = employeeId ? g.employee_has === true : g.company_allows;
            const blocked = employeeId !== undefined && !g.company_allows && !on;
            return (
              <li key={g.tool}>
                <span>
                  {labelOf(g)} {g.kind !== "agent_apps" && <Badge>{g.kind === "mcp" ? "MCP" : t("extensions.skillBadge")}</Badge>}
                  {!g.known && <Badge tone="warn">{t("extensions.noLongerInstalled")}</Badge>}
                  <br />
                  {g.kind === "agent_apps" ? <span className="faint">{t("extensions.agentAppsHint")}</span> : <span className="mono faint">{g.tool}</span>}
                  {employeeId && on && !g.company_allows && <span className="tone-warn"> · {t("extensions.companyDisallows")}</span>}
                  {blocked && <span className="faint"> · {t("extensions.allowCompanyFirst")}</span>}
                </span>
                <Switch label={t("extensions.switchFor", { label: labelOf(g), name })} compact checked={on} disabled={set.isPending || blocked || (!on && !along.named) || (!g.known && !on)} onChange={(v) => set.mutate({ g, on: v })} />
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}
