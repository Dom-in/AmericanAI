import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { EmptyState, ErrorState, IconButton, Panel, Skeleton, Switch } from "@/components/ui";
import { learningApi, type Lesson } from "@/lib/api-learning";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { SIGNAL_LABEL, firstPassText, reviewerLabel, splitMemory } from "@/lib/learning";
import { useEmployeeLessons, useEmployeeMemory, useEmployeeReviewStats } from "@/lib/queries";
import { ForgetAllButton, MemoryEditDialog, MemoryNotes, useRefreshMemory, type EditTarget } from "./MemoryParts";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";

/**
 * What an employee keeps in memory: the lessons it learned from reviews of
 * its work (given to its later runs) and the notes its memory tool wrote,
 * plus how its work fares at review. Correcting or deleting a memory,
 * forgetting everything and switching learning off are the owner's
 * decisions and are audited. Deletes remove the stored rows for good.
 */
export function LessonsPanel({ employeeId, name, names }: { employeeId: string; name: string; names: ReadonlyMap<string, string> }) {
  const client = useQueryClient();
  const lessons = useEmployeeLessons(employeeId);
  const stats = useEmployeeReviewStats(employeeId);
  const memory = useEmployeeMemory(employeeId);
  const [deleting, setDeleting] = useState<Lesson | null>(null);
  const [editing, setEditing] = useState<EditTarget | null>(null);
  const refreshAll = useRefreshMemory(employeeId);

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
      refreshAll();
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
  const m = memory.data;
  const notes = m ? splitMemory(m.items).notes : [];

  return (
    <Panel
      title={t("memory.title")}
      flush
      actions={
        <>
          {s && <Switch label={t("org.learnFromReviews")} checked={s.learning_enabled} disabled={toggle.isPending} onChange={(on) => toggle.mutate(on)} />}
          {m && <ForgetAllButton employeeId={employeeId} name={name} total={m.total} />}
        </>
      }
    >
      <div className="panel-body memory-intro">
        <p className="muted">{t("memory.lede", { name })}</p>
        {m && m.total > m.items.length && <p className="faint">{t("memory.cut", { shown: m.items.length, total: m.total })}</p>}
        {s && (
          <p className="muted">
            {rate ?? t("org.noReviewsYet", { name })}
            {s.send_backs > 0 && ` ${t("org.sendBacksTotal", { count: s.send_backs })}`}
            {!s.learning_enabled && ` ${t("org.learningOff")}`}
          </p>
        )}
        <Link to="/learned">{t("learned.noteLink")}</Link>
      </div>
      {stats.error && <ErrorState compact error={stats.error} title={t("org.reviewNumbersFailed")} onRetry={() => void stats.refetch()} />}
      <h3 className="memory-heading">{t("org.lessons")}</h3>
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
            <LessonRow key={l.memory.id} lesson={l} names={names} onEdit={() => setEditing({ id: l.memory.id, title: l.memory.title, content: l.memory.content })} onDelete={() => setDeleting(l)} />
          ))}
        </ul>
      )}
      <h3 className="memory-heading">{t("memory.notesHeading")}</h3>
      {memory.error && <ErrorState compact error={memory.error} title={t("memory.loadFailed")} onRetry={() => void memory.refetch()} />}
      {memory.isPending && (
        <div className="panel-body">
          <Skeleton lines={2} />
        </div>
      )}
      {m && <MemoryNotes employeeId={employeeId} name={name} items={notes} onEdit={setEditing} />}
      {editing && <MemoryEditDialog employeeId={employeeId} target={editing} onClose={() => setEditing(null)} />}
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

function LessonRow({ lesson, names, onEdit, onDelete }: { lesson: Lesson; names: ReadonlyMap<string, string>; onEdit: () => void; onDelete: () => void }) {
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
        <IconButton icon={Pencil} label={t("memory.editLesson")} onClick={onEdit} />
        <IconButton icon={Trash2} label={t("org.deleteLesson")} onClick={onDelete} />
      </span>
    </li>
  );
}
