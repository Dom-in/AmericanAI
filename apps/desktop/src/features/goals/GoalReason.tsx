import { Target } from "lucide-react";
import { goalOfTask } from "@/lib/goals";
import { t } from "@/lib/i18n";
import { useCompanyGoals } from "./useGoals";
import "./goals.css";

/**
 * What a task is for, for any task card, row or page. Shows nothing while
 * loading, when the task works towards no goal, or when goals cannot be read
 * (the Goals section reports that).
 *
 * `full` also shows why the goal matters; otherwise that is the tooltip.
 */
export function GoalReason({ companyId, taskId, full }: { companyId: string; taskId: string; full?: boolean }) {
  const goal = goalOfTask(useCompanyGoals(companyId).data, taskId);
  if (!goal) return null;
  return (
    <span className="goal-reason" title={full ? undefined : goal.why || undefined}>
      <Target size={12} aria-hidden />
      <span className={full ? "selectable" : "truncate"}>
        {t("goals.reason", { goal: goal.title })}
        {full && goal.why && <span className="goal-why">{goal.why}</span>}
      </span>
    </span>
  );
}
