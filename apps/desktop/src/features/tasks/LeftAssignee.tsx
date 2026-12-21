/** Says that a task waits because its employee is retired or suspended, and offers the two ways on. */
import { UserX } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link } from "react-router";
import { Button } from "@/components/ui";
import type { TaskView } from "@/lib/api";
import { useT } from "@/lib/i18n";

interface LeftAssigneeProps {
  code: NonNullable<TaskView["left_assignee"]>;
  name: string;
  id: string;
  /** False while an action of theirs still waits for the owner's decision: that comes first. */
  canGive: boolean;
  /** The form that gives the task to someone else. */
  children: ReactNode;
}

export function LeftAssignee({ code, name, id, canGive, children }: LeftAssigneeProps) {
  const t = useT();
  const [giving, setGiving] = useState(false);
  return (
    <div className="left-assignee" role="status">
      <UserX size={16} aria-hidden />
      <div className="left-assignee-body">
        <strong>{t(code === "task_employee_retired" ? "backend.start.retired" : "backend.start.suspended", { name })}</strong>
        <p className="muted">{t("leftAssignee.stays")}</p>
        {giving && canGive ? (
          children
        ) : (
          <div className="left-assignee-actions">
            {canGive && (
              <Button variant="primary" onClick={() => setGiving(true)}>
                {t("leftAssignee.other")}
              </Button>
            )}
            <Link to={`/employees/${id}`} className="btn btn-secondary">
              <span>{t("leftAssignee.back")}</span>
            </Link>
          </div>
        )}
      </div>
    </div>
  );
}
