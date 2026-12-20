import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Field, IconButton } from "@/components/ui";
import { learningApi, type EmployeeMemoryItem, type MemoryId } from "@/lib/api-learning";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { memoryKindLabel, memorySourceLabel } from "@/lib/learning";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";
import "./memory.css";

/** Everything that shows what an employee keeps is refreshed after a change. */
export function useRefreshMemory(employeeId: string) {
  const client = useQueryClient();
  return () => {
    void client.invalidateQueries({ queryKey: queryKeys.employeeMemory(employeeId) });
    void client.invalidateQueries({ queryKey: queryKeys.employeeLessons(employeeId) });
    void client.invalidateQueries({ queryKey: queryKeys.employeeReviewStats(employeeId) });
  };
}

export interface EditTarget {
  id: MemoryId;
  title: string;
  content: string;
}

/** Correct the title and text of one memory. The earlier wording stays in its history. */
export function MemoryEditDialog({ employeeId, target, onClose }: { employeeId: string; target: EditTarget; onClose: () => void }) {
  const refresh = useRefreshMemory(employeeId);
  const [title, setTitle] = useState(target.title);
  const [content, setContent] = useState(target.content);
  const save = useMutation({
    mutationFn: () =>
      learningApi.updateMemory(employeeId, target.id, {
        title: title.trim() === target.title ? null : title,
        content: content.trim() === target.content ? null : content,
      }),
    onSuccess: () => {
      refresh();
      toast("success", t("memory.saved"));
      onClose();
    },
  });
  const empty = content.trim() === "";
  const unchanged = title.trim() === target.title && content.trim() === target.content;

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("memory.editTitle")}
      description={t("memory.historyKept")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="edit-memory" busy={save.isPending} disabled={empty || unchanged}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="edit-memory"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <Field label={t("memory.titleLabel")} optional hint={t("memory.titleHint")}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...p} />}
        </Field>
        <Field label={t("memory.contentLabel")} error={empty ? t("memory.emptyRefused") : null}>
          {(p) => <textarea className="textarea" rows={6} value={content} onChange={(e) => setContent(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={t("memory.notSaved")} />}
      </form>
    </Dialog>
  );
}

/** The employee's own notes: everything it keeps except the lessons. */
export function MemoryNotes({ employeeId, name, items, onEdit }: { employeeId: string; name: string; items: EmployeeMemoryItem[]; onEdit: (target: EditTarget) => void }) {
  const refresh = useRefreshMemory(employeeId);
  const [deleting, setDeleting] = useState<EmployeeMemoryItem | null>(null);
  const remove = useMutation({
    mutationFn: (m: EmployeeMemoryItem) => learningApi.deleteMemory(employeeId, m.id),
    onSuccess: () => {
      refresh();
      setDeleting(null);
      toast("success", t("memory.deleted"));
    },
    onError: (err) => {
      setDeleting(null);
      toast("error", t("memory.notDeleted"), err.message);
    },
  });

  if (items.length === 0) {
    return (
      <EmptyState compact title={t("memory.noNotes")}>
        <p>{t("memory.noNotesBody", { name })}</p>
      </EmptyState>
    );
  }
  return (
    <>
      <ul className="fact-list">
        {items.map((m) => (
          <li key={m.id}>
            <span>
              {m.title && m.title !== m.content && <strong className="selectable">{m.title}</strong>}
              {m.title && m.title !== m.content && <br />}
              <span className="selectable">{m.content}</span>
              <br />
              <span className="faint">
                {memoryKindLabel(m.kind)}
                {` · ${memorySourceLabel(m.source.kind)}`}
                {m.version > 1 && ` · ${t("memory.editedVersion", { version: m.version })}`}
              </span>{" "}
              {m.superseded && <Badge>{t("memory.replaced")}</Badge>}
              {m.expired && <Badge>{t("memory.expired")}</Badge>}
            </span>
            <span className="row-actions">
              <span className="faint">{formatRelative(m.updated_at)}</span>
              <IconButton icon={Pencil} label={t("memory.edit")} onClick={() => onEdit({ id: m.id, title: m.title, content: m.content })} />
              <IconButton icon={Trash2} label={t("memory.delete")} onClick={() => setDeleting(m)} />
            </span>
          </li>
        ))}
      </ul>
      <ConfirmDialog
        open={deleting !== null}
        onClose={() => setDeleting(null)}
        onConfirm={() => deleting && remove.mutate(deleting)}
        title={t("memory.deleteTitle")}
        confirmLabel={t("memory.delete")}
        danger
        busy={remove.isPending}
      >
        <p>{t("memory.deleteBody", { name })}</p>
      </ConfirmDialog>
    </>
  );
}

/** "Forget everything": every memory of the employee, lessons included, removed for good. */
export function ForgetAllButton({ employeeId, name, total }: { employeeId: string; name: string; total: number }) {
  const refresh = useRefreshMemory(employeeId);
  const [confirming, setConfirming] = useState(false);
  const forget = useMutation({
    mutationFn: () => learningApi.forgetAll(employeeId),
    onSuccess: (removed) => {
      refresh();
      setConfirming(false);
      toast("success", t("memory.forgotten", { name, count: removed }));
    },
    onError: (err) => {
      setConfirming(false);
      toast("error", t("memory.notForgotten"), err.message);
    },
  });
  return (
    <>
      <Button size="sm" variant="ghost" icon={Trash2} onClick={() => setConfirming(true)} disabled={total === 0}>
        {t("memory.forgetAll")}
      </Button>
      <ConfirmDialog open={confirming} onClose={() => setConfirming(false)} onConfirm={() => forget.mutate()} title={t("memory.forgetTitle", { name })} confirmLabel={t("memory.forgetAll")} danger busy={forget.isPending}>
        <p>{t("memory.forgetBody", { count: total })}</p>
      </ConfirmDialog>
    </>
  );
}
