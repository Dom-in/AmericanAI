import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorState, Panel } from "@/components/ui";
import type { AppConnectionView, AppEntry } from "@/lib/api-apps";
import { appsApi } from "@/lib/api-apps";
import { extensionsApi } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { ACCESS_TONE, connectionStage } from "./logic";

/** A connected app: the next step, the real tool list, and disconnecting. */
export function ConnectionPanel({ app, connection }: { app: AppEntry; connection: AppConnectionView }) {
  const client = useQueryClient();
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const [confirming, setConfirming] = useState(false);
  const approve = useMutation({
    mutationFn: () => extensionsApi.mcpApproveLaunch(connection.server_id, connection.launch?.spec_hash ?? ""),
    onSuccess: refresh,
  });
  const test = useMutation({ mutationFn: () => appsApi.test(app.id), onSuccess: refresh });
  const accept = useMutation({ mutationFn: () => appsApi.acceptTools(app.id), onSuccess: refresh });
  const disconnect = useMutation({
    mutationFn: () => appsApi.disconnect(app.id),
    onSuccess: () => {
      refresh();
      toast("success", t("marketplaceApps.disconnectedToast", { name: app.name }), t("marketplaceApps.disconnectedToastBody"));
    },
  });
  const error = approve.error ?? test.error ?? accept.error ?? disconnect.error;
  return (
    <ConnectionPanelView
      connection={connection}
      onApproveLaunch={() => approve.mutate()}
      onTest={() => test.mutate()}
      onAccept={() => accept.mutate()}
      onDisconnect={() => (confirming ? disconnect.mutate() : setConfirming(true))}
      confirming={confirming}
      busy={approve.isPending || test.isPending || accept.isPending || disconnect.isPending}
      error={error}
    />
  );
}

export interface ConnectionPanelViewProps {
  connection: AppConnectionView;
  onApproveLaunch: () => void;
  onTest: () => void;
  onAccept: () => void;
  onDisconnect: () => void;
  confirming: boolean;
  busy: boolean;
  error: unknown;
}

export function ConnectionPanelView({ connection: c, onApproveLaunch, onTest, onAccept, onDisconnect, confirming, busy, error }: ConnectionPanelViewProps) {
  const stage = connectionStage(c);
  const who = c.scope.kind === "company" ? t("marketplaceApps.scopeCompany") : t("marketplaceApps.scopeEmployee");
  return (
    <Panel
      title={t("marketplaceApps.connectionTitle")}
      actions={
        <Button size="sm" variant={confirming ? "danger" : "danger-quiet"} busy={busy && confirming} onClick={onDisconnect}>
          {confirming ? t("marketplaceApps.disconnectConfirm") : t("marketplaceApps.disconnect")}
        </Button>
      }
    >
      <p className="muted">
        {who} · {t(`marketplaceApps.stage.${stage}`)}
      </p>
      {c.last_error && <p className="tone-danger selectable">{c.last_error}</p>}
      {stage === "approve_launch" && c.launch && (
        <div className="market-launch">
          <p>{t("marketplaceApps.launchExplain")}</p>
          <pre className="mono selectable">{c.launch.command}</pre>
          <Button variant="primary" busy={busy} onClick={onApproveLaunch}>
            {t("marketplaceApps.approveCommand")}
          </Button>
        </div>
      )}
      {stage !== "approve_launch" && stage !== "remove_needed" && (
        <Button busy={busy} onClick={onTest}>
          {c.tools.length === 0 ? t("marketplaceApps.testConnection") : t("marketplaceApps.testAgain")}
        </Button>
      )}
      {c.needs_review && (
        <div className="market-warning" role="alert">
          <strong>{t("marketplaceApps.newWriteTools")}</strong>
          <p>{c.added_write_tools.join(", ")}</p>
          <p className="muted">{t("marketplaceApps.newWriteToolsBody")}</p>
          <Button size="sm" busy={busy} onClick={onAccept}>
            {t("marketplaceApps.acceptTools")}
          </Button>
        </div>
      )}
      {c.tools.length > 0 && (
        <table className="table market-tools">
          <thead>
            <tr>
              <th>{t("marketplaceApps.toolName")}</th>
              <th>{t("marketplaceApps.toolAccess")}</th>
              <th>{t("marketplaceApps.toolState")}</th>
            </tr>
          </thead>
          <tbody>
            {c.tools.map((tool) => (
              <tr key={tool.name}>
                <td className="mono">{tool.name}</td>
                <td>
                  <Badge tone={ACCESS_TONE[tool.access]}>{t(`marketplaceApps.access.${tool.access}`)}</Badge>{" "}
                  {tool.access_source === "server_claim" && <span className="muted">{t("marketplaceApps.serverClaims")}</span>}
                </td>
                <td>{tool.enabled ? t("marketplaceApps.toolEnabled") : t("marketplaceApps.toolDisabled")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <p className="muted">
        {t("marketplaceApps.noAccessYet", { permission: c.permission ?? "" })} <Link to="/mcp">{t("marketplaceApps.reviewOnMcp")}</Link>
      </p>
      {error ? <ErrorState compact error={error} title={t("marketplaceApps.actionFailed")} /> : null}
    </Panel>
  );
}
