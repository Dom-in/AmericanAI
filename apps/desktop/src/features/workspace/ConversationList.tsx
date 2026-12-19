/** The workspace's conversation list and its rename dialog. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { MessageSquarePlus, Pencil, Trash2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { NavLink, useNavigate } from "react-router";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, IconButton, Skeleton, cx } from "@/components/ui";
import { api, type Conversation, type ConversationThread } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { rich } from "@/components/RichText";

// ---- conversation list ------------------------------------------------------

interface ListProps {
  conversations: Conversation[] | undefined;
  loading: boolean;
  error: Error | null;
  activeId: string | undefined;
  onNew: () => void;
}

export function ConversationList({ conversations, loading, error, activeId, onNew }: ListProps) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [renaming, setRenaming] = useState<Conversation | null>(null);
  const [deleting, setDeleting] = useState<Conversation | null>(null);

  const remove = useMutation({
    mutationFn: (c: Conversation) => api.conversationDelete(c.id),
    onSuccess: async (_r, c) => {
      setDeleting(null);
      client.removeQueries({ queryKey: queryKeys.conversationThread(c.id) });
      await client.invalidateQueries({ queryKey: queryKeys.conversationList });
      if (c.id === activeId) navigate("/workspace", { replace: true });
    },
    onError: (e) => toast("error", t("workspace.deleteFailed"), e.message),
  });

  return (
    <aside className="conv-list" aria-label={t("workspace.conversations")} data-route-focus="keep">
      <div className="conv-list-head">
        <h2>{t("workspace.conversations")}</h2>
        <IconButton icon={MessageSquarePlus} label={t("workspace.newConversationShortcut")} onClick={onNew} />
      </div>
      <div className="conv-list-scroll">
        {loading && <Skeleton lines={4} />}
        {error && <ErrorState compact error={error} />}
        {conversations && conversations.length === 0 && <p className="conv-list-empty faint">{t("workspace.noConversations")}</p>}
        <ul>
          {conversations?.map((c) => (
            <li key={c.id} className="conv-row">
              <NavLink to={`/workspace/${c.id}`} className={({ isActive }) => cx("conv-item", isActive && "is-active")}>
                <span className="truncate conv-title">{c.title}</span>
                <span className="faint truncate conv-meta">
                  {c.message_count === 0 ? t("workspace.empty") : formatRelative(c.updated_at)}
                  {c.model_id ? ` · ${c.model_id}` : ""}
                </span>
              </NavLink>
              <span className="conv-actions">
                <IconButton icon={Pencil} label={t("workspace.renameNamed", { title: c.title })} size={13} onClick={() => setRenaming(c)} />
                <IconButton icon={Trash2} label={t("workspace.deleteNamed", { title: c.title })} size={13} onClick={() => setDeleting(c)} />
              </span>
            </li>
          ))}
        </ul>
      </div>
      {renaming && <RenameDialog conversation={renaming} onClose={() => setRenaming(null)} />}
      <ConfirmDialog open={deleting !== null} onClose={() => setDeleting(null)} onConfirm={() => deleting && remove.mutate(deleting)} title={t("workspace.deleteTitle")} confirmLabel={t("common.delete")} danger busy={remove.isPending}>
        <p>{rich(t("workspace.deleteBody"), { title: <strong>{deleting?.title}</strong> })}</p>
        <p>{t("workspace.deleteUsageKept")}</p>
      </ConfirmDialog>
    </aside>
  );
}

function RenameDialog({ conversation, onClose }: { conversation: Conversation; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [title, setTitle] = useState(conversation.title);
  const rename = useMutation({
    mutationFn: () => api.conversationRename(conversation.id, title),
    onSuccess: async (updated) => {
      client.setQueryData<ConversationThread>(queryKeys.conversationThread(conversation.id), (t) => (t ? { ...t, conversation: updated } : t));
      await client.invalidateQueries({ queryKey: queryKeys.conversationList });
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (title.trim()) rename.mutate();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={t("workspace.renameTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="rename-form" busy={rename.isPending} disabled={!title.trim()}>
            {t("workspace.rename")}
          </Button>
        </>
      }
    >
      <form id="rename-form" className="form" onSubmit={submit}>
        <Field label={t("workspace.titleLabel")} error={rename.error?.message}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} autoFocus maxLength={120} {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}
