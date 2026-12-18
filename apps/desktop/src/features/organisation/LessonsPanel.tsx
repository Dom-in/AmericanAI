import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { EmptyState, ErrorState, IconButton, Panel, Skeleton, Switch } from "@/components/ui";
import { learningApi, type Lesson } from "@/lib/api-learning";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { SIGNAL_LABEL, firstPassText, reviewerLabel } from "@/lib/learning";
import { useEmployeeLessons, useEmployeeReviewStats } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";

/**
 * What an employee learned from reviews of its work, and how its work fares
 * at review. Lessons are given to the employee's later runs; deleting one or
 * switching learning off is the owner's decision and is audited.
 */
export function LessonsPanel({ employeeId, name, names }: { employeeId: string; name: string; names: ReadonlyMap<string, string> }) {
  const client = useQueryClient();
  const lessons = useEmployeeLessons(employeeId);
  const stats = useEmployeeReviewStats(employeeId);
  const [deleting, setDeleting] = useState<Lesson | null>(null);

  const refresh = () => {
    void client.invalidateQueries({ queryKey: queryKeys.employeeLessons(employeeId) });
    void client.invalidateQueries({ queryKey: queryKeys.employeeReviewStats(employeeId) });
  };
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => learningApi.setEnabled(employeeId, enabled),
    onSuccess: (_r, enabled) => {
      refresh();
      toast("success", enabled ? t("org.learnsAgain", { name }) : t("org.noLongerLearns", { name }));
    },
    onError: (err) => toast("error", t("org.learningNotChanged"), err.message),
  });
  const remove = useMutation({
    mutationFn: (lesson: Lesson) => learningApi.deleteLesson(employeeId, lesson.memory.id),
    onSuccess: () => {
      refresh();
      setDeleting(null);
      toast("success", t("org.lessonDeleted"));
    },
    onError: (err) => {
      setDeleting(null);
      toast("error", t("org.lessonNotDeleted"), err.message);
    },
  });

  const s = stats.data;
  const rate = s ? firstPassText(s) : null;

  return (
    <Panel
      title={t("org.lessons")}
      flush
      actions={s && <Switch label={t("org.learnFromReviews")} checked={s.learning_enabled} disabled={toggle.isPending} onChange={(on) => toggle.mutate(on)} />}
    >
      {stats.error && <ErrorState compact error={stats.error} title={t("org.reviewNumbersFailed")} onRetry={() => void stats.refetch()} />}
      {s && (
        <div className="panel-body">
          <p className="muted">
            {rate ?? t("org.noReviewsYet", { name })}
            {s.send_backs > 0 && ` ${t("org.sendBacksTotal", { count: s.send_backs })}`}
            {!s.learning_enabled && ` ${t("org.learningOff")}`}
          </p>
        </div>
      )}
      {lessons.error && <ErrorState compact error={lessons.error} title={t("org.lessonsLoadFailed")} onRetry={() => void lessons.refetch()} />}
      {lessons.isPending && (
        <div className="panel-body">
          <Skeleton lines={2} />
        </div>
      )}
      {lessons.data && lessons.data.length === 0 && (
        <EmptyState compact title={t("org.noLessons")}>
          <p>{t("org.noLessonsBody", { name })}</p>
        </EmptyState>
      )}
      {lessons.data && lessons.data.length > 0 && (
        <ul className="fact-list">
          {lessons.data.map((l) => (
            <LessonRow key={l.memory.id} lesson={l} names={names} onDelete={() => setDeleting(l)} />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={deleting !== null}
        onClose={() => setDeleting(null)}
        onConfirm={() => deleting && remove.mutate(deleting)}
        title={t("org.deleteLessonTitle")}
        confirmLabel={t("org.deleteLesson")}
        danger
        busy={remove.isPending}
      >
        <p>{t("org.deleteLessonBody", { name })}</p>
      </ConfirmDialog>
    </Panel>
  );
}

function LessonRow({ lesson, names, onDelete }: { lesson: Lesson; names: ReadonlyMap<string, string>; onDelete: () => void }) {
  const last = lesson.occurrences[lesson.occurrences.length - 1];
  return (
    <li>
      <span>
        <span className="selectable">{lesson.memory.content}</span>
        <br />
        <span className="faint">
          {SIGNAL_LABEL[lesson.signal]}
          {last && ` ${t("org.by", { name: reviewerLabel(last.reviewer, names) })}`}
          {lesson.count > 1 && ` · ${t("org.taughtTimes", { count: lesson.count })}`}
          {last?.task && (
            <>
              {" · "}
              <Link to={`/tasks/${last.task}`} className="link-btn">
                {t("org.taskLink")}
              </Link>
            </>
          )}
        </span>
      </span>
      <span className="row-actions">
        <span className="faint">{formatRelative(lesson.last_recorded_at)}</span>
        <IconButton icon={Trash2} label={t("org.deleteLesson")} onClick={onDelete} />
      </span>
    </li>
  );
}
