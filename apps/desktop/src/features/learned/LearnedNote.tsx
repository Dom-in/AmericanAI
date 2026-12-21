import { GraduationCap } from "lucide-react";
import { Link } from "react-router";
import { t } from "@/lib/i18n";
import { lessonText } from "@/lib/learned";
import { useTaskLearned } from "./useLearned";
import "./learned.css";

/**
 * A quiet line on a task's page when something was learned from it. Shows nothing while loading,
 * when nothing was learned, or when it cannot be read: it is a note, never a warning.
 */
export function LearnedNote({ taskId }: { taskId: string }) {
  const lessons = (useTaskLearned(taskId).data ?? []).filter((i) => i.kind === "lesson" && (i.state === "trying" || i.state === "kept"));
  const first = lessons[0];
  if (!first) return null;
  return (
    <p className="learned-note">
      <GraduationCap size={14} aria-hidden />
      <span>
        {t("learned.note", { name: first.employee_name, lesson: lessonText(first) })} <Link to="/learned">{t("learned.noteLink")}</Link>
      </span>
    </p>
  );
}
