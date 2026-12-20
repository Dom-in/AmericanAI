import { Plug, Plus } from "lucide-react";
import { useState } from "react";
import { Button, EmptyState, ErrorState, Page, Skeleton } from "@/components/ui";
import type { McpServerView } from "@/lib/api-extensions";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { useMcpServers } from "@/lib/queries";
import { AddServerDialog } from "./AddServerDialog";
import { ApproveForEmployeesDialog } from "./ApproveForEmployeesDialog";
import { McpServerPanel } from "./McpServerPanel";
import { useT } from "@/lib/i18n";

export function McpPage() {
  const t = useT();
  const servers = useMcpServers();
  const [adding, setAdding] = useState(false);
  const [approving, setApproving] = useState<McpServerView | null>(null);
  return (
    <Page
      wide
      title={t("extensions.mcpTitle")}
      description={t("extensions.mcpDescription")}
      actions={
        servers.data && servers.data.length > 0 ? (
          <Button variant="primary" icon={Plus} onClick={() => setAdding(true)}>
            {t("extensions.addServer")}
          </Button>
        ) : undefined
      }
    >
      {servers.error && <ErrorState error={servers.error} title={t("extensions.mcpLoadFailed")} onRetry={() => void servers.refetch()} />}
      {servers.isPending && <Skeleton lines={4} />}
      {servers.data && servers.data.length === 0 && (
        <EmptyState icon={Plug} title={t("extensions.noServers")} actions={<Button variant="primary" onClick={() => setAdding(true)}>{t("extensions.addAServer")}</Button>}>
          {t("extensions.noServersBody")}
        </EmptyState>
      )}
      {servers.data?.map((v) => (
        <McpServerPanel key={v.server.id} view={v} onApprove={() => setApproving(v)} />
      ))}
      {servers.data && servers.data.length > 0 && (
        <MoreOptions label={t("extensions.mcpRulesTitle")}>
          <p className="muted">{t("extensions.mcpRules")}</p>
        </MoreOptions>
      )}
      <AddServerDialog open={adding} onClose={() => setAdding(false)} />
      <ApproveForEmployeesDialog view={approving} onClose={() => setApproving(null)} />
    </Page>
  );
}
