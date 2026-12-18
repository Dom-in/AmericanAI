import { Plus } from "lucide-react";
import { useState } from "react";
import { Button, EmptyState, ErrorState, Page, Skeleton } from "@/components/ui";
import type { McpServerView } from "@/lib/api-extensions";
import { useMcpServers } from "@/lib/queries";
import { AddServerDialog } from "./AddServerDialog";
import { ApproveForEmployeesDialog } from "./ApproveForEmployeesDialog";
import { McpServerPanel } from "./McpServerPanel";

export function McpPage() {
  const servers = useMcpServers();
  const [adding, setAdding] = useState(false);
  const [approving, setApproving] = useState<McpServerView | null>(null);
  return (
    <Page
      wide
      title="MCP servers"
      description="Third-party tool servers your AI employees may use once you approve them. Each one is untrusted until you say otherwise, and employees need it granted by both their company and themselves. Newly approved servers reach employees after AmericanAI restarts."
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setAdding(true)}>
          Add server
        </Button>
      }
    >
      {servers.error && <ErrorState error={servers.error} title="MCP servers could not be loaded" onRetry={() => void servers.refetch()} />}
      {servers.isPending && <Skeleton lines={4} />}
      {servers.data && servers.data.length === 0 && (
        <EmptyState title="No MCP servers" actions={<Button onClick={() => setAdding(true)}>Add a server</Button>}>
          <p>Add a program on this computer or a remote service that speaks the Model Context Protocol. Nothing runs and no employee can use it until you approve each step.</p>
        </EmptyState>
      )}
      {servers.data?.map((v) => (
        <McpServerPanel key={v.server.id} view={v} onApprove={() => setApproving(v)} />
      ))}
      <AddServerDialog open={adding} onClose={() => setAdding(false)} />
      <ApproveForEmployeesDialog view={approving} onClose={() => setApproving(null)} />
    </Page>
  );
}
