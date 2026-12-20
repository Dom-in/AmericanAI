import { CalendarClock } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui";
import type { SkillProposal } from "@/lib/api-skill-proposals";
import { useT } from "@/lib/i18n";
import { ScheduleSkillDialog } from "./ScheduleSkillDialog";

/** Shown after a saved skill was approved: the optional next step. */
export function SkillReady({ proposal }: { proposal: SkillProposal }) {
  const t = useT();
  const [scheduling, setScheduling] = useState(false);
  return (
    <div className="row-actions" role="status">
      <span>{t("saveAsSkill.ready", { skill: proposal.skill_name })}</span>
      <Button size="sm" icon={CalendarClock} onClick={() => setScheduling(true)}>
        {t("saveAsSkill.schedule")}
      </Button>
      {scheduling && <ScheduleSkillDialog proposal={proposal} onClose={() => setScheduling(false)} />}
    </div>
  );
}
