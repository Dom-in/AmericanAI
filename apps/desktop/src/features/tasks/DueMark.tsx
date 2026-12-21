import { CalendarClock } from "lucide-react";
import type { IsoDateTime, TaskStatus } from "@/lib/api";
import { formatDate, formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";
import { cx } from "@/components/ui";
import { dueState } from "./due";

/**
 * A task's deadline. Open tasks past it read as overdue and those due within a day as due soon;
 * finished tasks show the plain date. The state is in the text, not only in the colour.
 */
export function DueMark({ deadline, status, compact }: { deadline: IsoDateTime | null; status: TaskStatus; compact?: boolean }) {
  if (!deadline) return compact ? null : <span className="muted">{t("tasks.none")}</span>;
  const state = dueState(deadline, status);
  const date = formatDate(deadline);
  const text = state === "overdue" ? t("tasks.dueOverdue", { date }) : state === "soon" ? t("tasks.dueSoon", { date }) : compact ? t("tasks.dueOn", { date }) : date;
  return (
    <span className={cx("due-mark", state && `due-${state}`)} title={formatDateTime(deadline)}>
      {compact && <CalendarClock size={12} aria-hidden />}
      <span>{text}</span>
    </span>
  );
}
