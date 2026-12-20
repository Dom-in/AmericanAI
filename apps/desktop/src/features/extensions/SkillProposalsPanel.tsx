import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, X } from "lucide-react";
import { useState } from "react";
import { Badge, Button, ErrorState, Panel, Switch } from "@/components/ui";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { needsAcknowledgement, skillProposalsApi, type SkillProposal } from "@/lib/api-skill-proposals";
import { toast } from "@/lib/toast";

const proposalsKey = [...queryKeys.extensions, "skill-proposals"] as const;

/** Skills drafted from finished work, waiting for the owner. Hidden when none wait. */
export function SkillProposalsPanel() {
  const t = useT();
  const list = useQuery({ queryKey: proposalsKey, queryFn: () => skillProposalsApi.list("pending") });
  if (list.error) return <ErrorState error={list.error} title={t("extensions.proposalsLoadFailed")} onRetry={() => void list.refetch()} />;
  if (!list.data || list.data.length === 0) return null;
  return (
    <Panel title={t("extensions.proposalsTitle")}>
      <ul className="plain-list stack">
        {list.data.map((p) => (
          <ProposalItem key={p.id} proposal={p} />
        ))}
      </ul>
    </Panel>
  );
}

function ProposalItem({ proposal: p }: { proposal: SkillProposal }) {
  const t = useT();
  const client = useQueryClient();
  const [acknowledged, setAcknowledged] = useState(false);
  const [reason, setReason] = useState("");
  const mustAcknowledge = needsAcknowledgement(p);
  const done = () => {
    void client.invalidateQueries({ queryKey: queryKeys.extensions });
  };
  const approve = useMutation({
    mutationFn: () => skillProposalsApi.approve(p, acknowledged),
    onSuccess: () => {
      toast("success", t("extensions.proposalApproved", { name: p.skill_name }));
      done();
    },
    onError: (e) => toast("error", t("extensions.proposalDecideFailed"), e.message),
  });
  const reject = useMutation({
    mutationFn: () => skillProposalsApi.reject(p.id, reason.trim()),
    onSuccess: () => {
      toast("success", t("extensions.proposalRejected", { name: p.skill_name }));
      done();
    },
    onError: (e) => toast("error", t("extensions.proposalDecideFailed"), e.message),
  });
  const busy = approve.isPending || reject.isPending;
  return (
    <li className="stack">
      <div className="row-actions">
        <strong>{p.skill_name}</strong>
        {p.findings.length > 0 && <Badge tone={mustAcknowledge ? "danger" : "warn"}>{t("extensions.proposalFindings", { count: p.findings.length })}</Badge>}
      </div>
      <p className="faint">{t("extensions.proposalUntrusted")}</p>
      <pre className="code-plain selectable">{p.skill_md}</pre>
      {p.findings.length > 0 && (
        <ul className="plain-list faint selectable">
          {p.findings.map((f, i) => (
            <li key={i}>{f.message}</li>
          ))}
        </ul>
      )}
      {mustAcknowledge && <Switch checked={acknowledged} onChange={setAcknowledged} label={t("extensions.proposalAcknowledge")} />}
      <div className="row-actions">
        <Button size="sm" variant="primary" icon={Check} busy={approve.isPending} disabled={busy || (mustAcknowledge && !acknowledged)} onClick={() => approve.mutate()}>
          {t("extensions.proposalApprove")}
        </Button>
        <input className="input" aria-label={t("extensions.proposalRejectReason")} placeholder={t("extensions.proposalRejectReason")} value={reason} onChange={(e) => setReason(e.target.value)} />
        <Button size="sm" icon={X} busy={reject.isPending} disabled={busy} onClick={() => reject.mutate()}>
          {t("extensions.proposalReject")}
        </Button>
      </div>
    </li>
  );
}
