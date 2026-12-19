import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, X } from "lucide-react";
import { Button, ErrorState, Panel } from "@/components/ui";
import type { CompanyId } from "@/lib/api";
import { staffingApi, type BossProposal } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { t as tt } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useEmployeeNames } from "@/lib/useEmployeeNames";

/** A boss's proposed models for a hire, waiting for the owner ("Ask me"). Hidden when none wait. */
export function BossProposalsPanel({ companyId }: { companyId: CompanyId }) {
  const client = useQueryClient();
  const nameOf = useEmployeeNames(companyId);
  const proposals = useQuery({ queryKey: [...queryKeys.staffing, "boss-proposals", companyId], queryFn: () => staffingApi.bossProposals(companyId) });
  const decide = useMutation({
    mutationFn: ({ p, approve }: { p: BossProposal; approve: boolean }) => staffingApi.decideBossProposal(p.id, approve, ""),
    onSuccess: (_d, { approve }) => {
      void client.invalidateQueries({ queryKey: queryKeys.staffing });
      toast("success", approve ? tt("companies.bossProposalApproved") : tt("companies.bossProposalDeclined"));
    },
    onError: (e) => toast("error", tt("companies.bossProposalDecideFailed"), e.message),
  });
  if (proposals.error) return <ErrorState error={proposals.error} title={tt("companies.bossProposalsFailed")} onRetry={() => void proposals.refetch()} />;
  const pending = (proposals.data ?? []).filter((p) => p.status === "pending");
  if (pending.length === 0) return null;
  return (
    <Panel title={tt("companies.bossProposalsTitle")} flush>
      <ul className="link-list">
        {pending.map((p) => (
          <li key={p.id} className="row-between">
            <span>{tt("companies.bossProposalBody", { boss: nameOf(p.boss_id) ?? "?", hire: nameOf(p.hire_id) ?? "?", reason: p.reason })}</span>
            <span className="panel-actions">
              <Button size="sm" icon={Check} busy={decide.isPending && decide.variables.p.id === p.id && decide.variables.approve} onClick={() => decide.mutate({ p, approve: true })}>
                {tt("companies.bossProposalApprove")}
              </Button>
              <Button size="sm" icon={X} disabled={decide.isPending} onClick={() => decide.mutate({ p, approve: false })}>
                {tt("companies.bossProposalDecline")}
              </Button>
            </span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
