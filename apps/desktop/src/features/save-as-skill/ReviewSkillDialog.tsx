import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import type { SkillProposal } from "@/lib/api-skill-proposals";
import { ProposalItem } from "@/features/extensions/SkillProposalsPanel";
import { useT } from "@/lib/i18n";

/**
 * The normal skill review (same card, same command as on the Skills page) for
 * the skill drafted from one run, without leaving the run.
 */
export function ReviewSkillDialog({ proposal, onApproved, onClose }: { proposal: SkillProposal; onApproved: (p: SkillProposal) => void; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={t("saveAsSkill.reviewTitle")}
      footer={
        <Button variant="ghost" onClick={onClose}>
          {t("saveAsSkill.later")}
        </Button>
      }
    >
      <ul className="plain-list">
        <ProposalItem proposal={proposal} onApproved={onApproved} onRejected={onClose} />
      </ul>
    </Dialog>
  );
}
