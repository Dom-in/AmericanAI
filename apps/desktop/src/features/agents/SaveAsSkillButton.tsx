import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Sparkles } from "lucide-react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui";
import type { RunId } from "@/lib/api";
import { skillProposalsApi } from "@/lib/api-skill-proposals";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** "Save as skill" for a finished run with a task: drafts a proposal (nothing is installed) and opens the Skills page. */
export function SaveAsSkillButton({ runId }: { runId: RunId }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const save = useMutation({
    mutationFn: () => skillProposalsApi.saveRun(runId, ""),
    onSuccess: (r) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", r.created ? t("extensions.proposalDrafted", { name: r.proposal.skill_name }) : t("extensions.proposalExists", { name: r.proposal.skill_name }));
      void navigate("/skills");
    },
    onError: (e) => toast("error", t("extensions.proposalSaveFailed"), e.message),
  });
  return (
    <Button icon={Sparkles} busy={save.isPending} onClick={() => save.mutate()}>
      {t("extensions.saveAsSkill")}
    </Button>
  );
}
