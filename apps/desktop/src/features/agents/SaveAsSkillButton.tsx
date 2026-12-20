import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarClock, Sparkles } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui";
import { ReviewSkillDialog } from "@/features/save-as-skill/ReviewSkillDialog";
import { ScheduleSkillDialog } from "@/features/save-as-skill/ScheduleSkillDialog";
import { proposalOfRun } from "@/features/save-as-skill/schedule";
import type { RunId } from "@/lib/api";
import { skillProposalsApi, type SkillProposal } from "@/lib/api-skill-proposals";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/**
 * Turns a finished run into a skill, one step at a time: save it, read and
 * approve it, then (if wanted) run it on a schedule. The button always offers
 * the step that comes next, so it can be left and picked up later.
 *
 * Self-contained: mount it anywhere with the id of a run that is `completed`
 * and has a task; the backend refuses any other run.
 */
export function SaveAsSkillButton({ runId }: { runId: RunId }) {
  const client = useQueryClient();
  const [reviewing, setReviewing] = useState<SkillProposal | null>(null);
  const [scheduling, setScheduling] = useState<SkillProposal | null>(null);
  const saved = useQuery({ queryKey: [...queryKeys.extensions, "skill-proposals", "all"], queryFn: () => skillProposalsApi.list(null) });
  const known = proposalOfRun(saved.data ?? [], runId);
  const save = useMutation({
    mutationFn: () => skillProposalsApi.saveRun(runId, ""),
    onSuccess: (r) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      if (r.proposal.state === "pending") setReviewing(r.proposal);
      else toast("info", t("extensions.proposalExists", { name: r.proposal.skill_name }));
    },
    onError: (e) => toast("error", t("extensions.proposalSaveFailed"), e.message),
  });

  return (
    <>
      {known?.state === "approved" ? (
        <Button icon={CalendarClock} onClick={() => setScheduling(known)}>
          {t("saveAsSkill.schedule")}
        </Button>
      ) : known?.state === "rejected" ? (
        <Button icon={Sparkles} disabled title={t("saveAsSkill.wasRejected")}>
          {t("extensions.saveAsSkill")}
        </Button>
      ) : known?.state === "pending" ? (
        <Button icon={Sparkles} onClick={() => setReviewing(known)}>
          {t("saveAsSkill.review")}
        </Button>
      ) : (
        <Button icon={Sparkles} busy={save.isPending || saved.isPending || known?.state === "approving"} onClick={() => save.mutate()}>
          {t("extensions.saveAsSkill")}
        </Button>
      )}
      {reviewing && (
        <ReviewSkillDialog
          proposal={reviewing}
          onClose={() => setReviewing(null)}
          onApproved={(p) => {
            setReviewing(null);
            setScheduling(p);
          }}
        />
      )}
      {scheduling && <ScheduleSkillDialog proposal={scheduling} onClose={() => setScheduling(null)} />}
    </>
  );
}
