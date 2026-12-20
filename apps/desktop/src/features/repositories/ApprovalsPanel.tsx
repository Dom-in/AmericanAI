/**
 * Pushes and stale-branch cleanups repository sync is waiting on a person
 * for (`repo_sync_approvals`). Approving a cleanup carries it out; approving
 * a push starts a sync that makes it. Shown only when something is pending.
 */
import { Check, X } from "lucide-react";
import { useState } from "react";
import { Badge, Button, Panel } from "@/components/ui";
import { formatRelative } from "@/lib/format";
import { toast } from "@/lib/toast";
import { useAdapterLoad } from "./common";
import type { RepoApproval, RepoApprovalOutcome, RepoSyncView, RepositoriesApi } from "./types";
import { useT } from "@/lib/i18n";

export const APPROVALS_LIMIT = 20;

export interface ApprovalsPanelProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  /** After a decision whose cleanup or sync changed the repository. */
  onChanged: () => void;
}

export function ApprovalsPanel({ api, view, onChanged }: ApprovalsPanelProps) {
  const list = api.approvals;
  const id = view.repository_id;
  const { load, reload } = useAdapterLoad<RepoApproval[]>(() => (list ? list(id, APPROVALS_LIMIT) : Promise.resolve([])), id);
  if (!list || !api.decideApproval || load.status !== "ready") return null;
  const pending = load.data.filter((a) => a.status === "pending");
  if (pending.length === 0) return null;
  return <ApprovalsBody items={pending} decide={api.decideApproval} onDecided={() => { reload(); onChanged(); }} />;
}

export function ApprovalsBody({ items, decide, onDecided }: { items: RepoApproval[]; decide: (approvalId: string, approve: boolean) => Promise<RepoApprovalOutcome>; onDecided: () => void }) {
  const t = useT();
  const [busy, setBusy] = useState<string | null>(null);
  const act = async (item: RepoApproval, approve: boolean) => {
    setBusy(item.id);
    try {
      const outcome = await decide(item.id, approve);
      if (outcome.follow_up_error) toast("error", t("repositories.approvals.followUpFailed"), outcome.follow_up_error);
      else toast("success", t(approve ? "repositories.approvals.approved" : "repositories.approvals.rejected"));
      onDecided();
    } catch (e) {
      toast("error", t("repositories.approvals.decideFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <Panel title={t("repositories.approvals.title")} flush>
      <ul className="rp-approvals">
        {items.map((item) => (
          <li key={item.id} className="rp-approval">
            <div className="rp-approval-text">
              <Badge tone="warn">{t(`repositories.approvals.kind.${item.kind}`)}</Badge>
              <span>{item.summary}</span>
              <span className="muted">{t("repositories.approvals.requested", { when: formatRelative(item.requested_at) })}</span>
            </div>
            <div className="rp-toolbar-actions">
              <Button size="sm" variant="primary" icon={Check} busy={busy === item.id} disabled={busy !== null} onClick={() => void act(item, true)}>
                {t("repositories.approvals.approve")}
              </Button>
              <Button size="sm" icon={X} disabled={busy !== null} onClick={() => void act(item, false)}>
                {t("repositories.approvals.reject")}
              </Button>
            </div>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
