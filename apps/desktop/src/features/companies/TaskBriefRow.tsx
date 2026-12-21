import { Link } from "react-router";
import { TaskStatusMark } from "@/components/work";
import { GoalReason } from "@/features/goals/GoalReason";
import type { TaskBrief } from "@/lib/api";
import { t as tt } from "@/lib/i18n";
import { backendLine, taskTitle, taskWaits } from "@/lib/backendText";

export function TaskBriefRow({ task, showCompany }: { task: TaskBrief; showCompany?: boolean }) {
  return (
    <li>
      <Link to={task.status === "reviewing" ? "/reviews" : `/tasks/${task.id}`} className="link-row">
        <span className="truncate">{taskTitle(task.title)}</span>
        <span className="link-row-end">
          <GoalReason companyId={task.company_id} taskId={task.id} />
          {task.status_reason && <span className="muted truncate">{backendLine(task.status_reason.message, taskWaits(task.status))}</span>}
          <span className="faint">
            {[showCompany && task.company_name, task.assignee_name ?? tt("tasks.unassigned")].filter(Boolean).join(" · ")}
          </span>
          <TaskStatusMark status={task.status} />
        </span>
      </Link>
    </li>
  );
}
