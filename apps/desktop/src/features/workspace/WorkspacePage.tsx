import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, CircleStop, MessageSquarePlus, Pencil, Send, Sparkles, Trash2 } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { NavLink, useNavigate, useParams } from "react-router";
import { useAppActions } from "@/app/actions";
import { useAnnounce } from "@/components/Announcer";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Field, IconButton, Skeleton, Spinner, cx } from "@/components/ui";
import { api, type Conversation, type ConversationThread, type ModelEntry, type ReplyMeta } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { findModel, isSelectable } from "@/lib/models";
import { useConversationThread, useConversations, useEmergencyStop, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { clearTurnStartFailure, startTurn, stopTurn, useActiveTurn, useTurnStartFailure } from "@/lib/turns";
import { TodayPanel } from "@/features/home/TodayPanel";
import { Markdown } from "./Markdown";
import { MessageView } from "./MessageView";
import { ModelPicker } from "./ModelPicker";
import { rich } from "./rich";

export function WorkspacePage() {
  const t = useT();
  const { conversationId } = useParams();
  const navigate = useNavigate();
  const conversations = useConversations();
  const actions = useAppActions();

  // Opening the workspace without a conversation selects the most recent one.
  const first = conversations.data?.[0]?.id;
  useEffect(() => {
    if (!conversationId && first) navigate(`/workspace/${first}`, { replace: true });
  }, [conversationId, first, navigate]);

  return (
    <div className="with-today">
      <div className="workspace">
        <ConversationList conversations={conversations.data} loading={conversations.isPending} error={conversations.error} activeId={conversationId} onNew={() => void actions.newConversation()} />
        <section className="thread-pane" aria-label={t("workspace.conversation")}>
          {conversationId ? (
            <ThreadView key={conversationId} conversationId={conversationId} />
          ) : conversations.isPending ? (
            <Skeleton />
          ) : (
            <div className="thread-empty">
              <EmptyState
                icon={Sparkles}
                title={t("workspace.startTitle")}
                actions={
                  <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
                    {t("workspace.newConversation")}
                  </Button>
                }
              >
                <p>{t("workspace.startBody")}</p>
              </EmptyState>
            </div>
          )}
        </section>
      </div>
      <TodayPanel />
    </div>
  );
}

// ---- conversation list ------------------------------------------------------

interface ListProps {
  conversations: Conversation[] | undefined;
  loading: boolean;
  error: Error | null;
  activeId: string | undefined;
  onNew: () => void;
}

function ConversationList({ conversations, loading, error, activeId, onNew }: ListProps) {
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

// ---- thread -------------------------------------------------------------------

function ThreadView({ conversationId }: { conversationId: string }) {
  const t = useT();
  const client = useQueryClient();
  const thread = useConversationThread(conversationId);
  const models = useModels();
  const stop = useEmergencyStop();
  const turn = useActiveTurn(conversationId);
  const startFailure = useTurnStartFailure(conversationId);
  const actions = useAppActions();
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const [away, setAway] = useState(false);
  const [draft, setDraft] = useState("");

  const conversation = thread.data?.conversation;
  const messages = thread.data?.messages ?? [];
  const allModels = useMemo(() => models.data ?? [], [models.data]);
  const stored = findModel(allModels, conversation?.account_id ?? null, conversation?.model_id ?? null);
  const selected = stored && isSelectable(stored) ? stored : undefined;
  const staleLabel = !selected && conversation?.model_id ? conversation.model_id : null;
  const stopped = stop.data?.engaged ?? false;
  const generating = turn !== undefined;

  // Keep the newest content in view while the user has not scrolled away from it.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [messages.length, turn?.text, turn?.pendingUserText, startFailure]);

  // Screen-reader users hear when a reply arrives; the stream itself is not live.
  // A failed reply is announced by its own alert, so only success and stops are spoken here.
  const announce = useAnnounce();
  const awaitingAfter = useRef<string | null | undefined>(undefined);
  const lastMessage = messages[messages.length - 1];
  useEffect(() => {
    if (generating) {
      if (awaitingAfter.current === undefined) awaitingAfter.current = lastMessage?.id ?? null;
      return;
    }
    if (awaitingAfter.current === undefined) return;
    if (startFailure) {
      awaitingAfter.current = undefined;
      return;
    }
    if (!lastMessage || lastMessage.id === awaitingAfter.current || lastMessage.role !== "assistant") return;
    awaitingAfter.current = undefined;
    if (lastMessage.error) return;
    const model = lastMessage.reply?.model_id ?? t("workspace.theModel");
    announce(t(lastMessage.reply?.cancelled ? "workspace.replyStopped" : "workspace.replyFinished", { model }));
  }, [generating, lastMessage, startFailure, announce, t]);

  useEffect(() => {
    if (!generating) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && !document.querySelector("dialog[open]")) void stopTurn(conversationId);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [generating, conversationId]);

  const pick = useMutation({
    mutationFn: (m: ModelEntry) => api.conversationSetModel(conversationId, m.account_id, m.info.model_id),
    onSuccess: async (updated) => {
      client.setQueryData<ConversationThread>(queryKeys.conversationThread(conversationId), (t) => (t ? { ...t, conversation: updated } : t));
      await client.invalidateQueries({ queryKey: queryKeys.conversationList });
    },
    onError: (e) => toast("error", t("workspace.modelChangeFailed"), e.message),
  });

  const begin = (text: string | null) => {
    if (!selected || generating) return;
    stickRef.current = true;
    setAway(false);
    void startTurn(client, { conversationId, text, accountId: selected.account_id, accountName: selected.account_name, modelId: selected.info.model_id });
  };

  const send = () => {
    const text = draft.trim();
    if (!text || !selected || generating || stopped) return;
    setDraft("");
    begin(text);
  };

  if (thread.isPending) return <Skeleton lines={5} />;
  if (thread.error || !conversation) {
    return (
      <div className="thread-empty">
        <ErrorState error={thread.error ?? new Error(t("workspace.notFound"))} title={t("workspace.openFailed")} onRetry={() => void thread.refetch()} />
      </div>
    );
  }

  const noModels = models.data !== undefined && allModels.filter(isSelectable).length === 0;
  const last = messages[messages.length - 1];
  const canRegenerate = !generating && !stopped && selected !== undefined && last !== undefined && last.role === "assistant";
  let previousReply: ReplyMeta | null = null;

  return (
    <>
      <header className="thread-head">
        <h1 className="truncate" title={conversation.title}>
          {conversation.title}
        </h1>
        <ModelPicker models={allModels} selected={selected} staleLabel={staleLabel} onSelect={(m) => pick.mutate(m)} disabled={models.isPending} />
      </header>

      <div
        className="thread-scroll"
        ref={scrollRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          stickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
          setAway(!stickRef.current);
        }}
      >
        <div className="thread-column" role="log" aria-label={t("workspace.messages")} aria-live="off">
          {messages.length === 0 && !turn && (
            <div className="thread-start">
              {noModels ? (
                <EmptyState
                  icon={Sparkles}
                  title={t("workspace.noModelTitle")}
                  actions={
                    <>
                      <Button variant="primary" onClick={actions.openAddAccount}>
                        {t("workspace.addAccount")}
                      </Button>
                      <Button onClick={() => void actions.addMockAccount()}>{t("workspace.useMock")}</Button>
                    </>
                  }
                >
                  <p>{t("workspace.noModelBody")}</p>
                </EmptyState>
              ) : (
                <EmptyState icon={Sparkles} title={t("workspace.askTitle")}>
                  <p>
                    {selected
                      ? rich(t("workspace.firstReply", { account: selected.account_name }), { model: <strong>{selected.info.display_name}</strong> })
                      : t("workspace.chooseToBegin")}
                  </p>
                  {selected?.provider === "mock" && <p>{t("workspace.mockNote")}</p>}
                </EmptyState>
              )}
            </div>
          )}

          {messages.map((m, i) => {
            const reply = m.role === "assistant" ? m.reply : null;
            const switched = reply && previousReply && (previousReply.account_id !== reply.account_id || previousReply.model_id !== reply.model_id) ? previousReply : null;
            if (reply) previousReply = reply;
            const isLast = i === messages.length - 1;
            return <MessageView key={m.id} message={m} switchedFrom={switched} onRegenerate={isLast && canRegenerate ? () => begin(null) : undefined} />;
          })}

          {turn?.pendingUserText && (
            <article className="msg msg-user is-pending" aria-label={t("workspace.you")}>
              <header className="msg-head">
                <span className="msg-author">{t("workspace.you")}</span>
                <span className="faint">{t("workspace.sending")}</span>
              </header>
              <div className="msg-body msg-plain selectable">{turn.pendingUserText}</div>
            </article>
          )}

          {turn && (
            <article className="msg msg-assistant is-streaming" aria-label={t("workspace.replyFrom", { model: turn.modelId })} aria-busy>
              <header className="msg-head">
                <span className="msg-author">{turn.modelId}</span>
                <span className="faint">{turn.accountName}</span>
                {selected?.provider === "mock" && <Badge tone="warn">{t("workspace.mockOutput")}</Badge>}
                <Spinner label={t(turn.stopping ? "workspace.stopping" : turn.text ? "workspace.generating" : "workspace.waitingFirst")} />
                <Elapsed since={turn.startedAt} />
              </header>
              {turn.text && (
                <div className="msg-body">
                  <Markdown text={turn.text} streaming />
                </div>
              )}
            </article>
          )}

          {startFailure && (
            <div className="thread-start-failure">
              <ErrorState error={startFailure.error} title={t(startFailure.error.code === "permission_denied" ? "workspace.notSentStop" : "workspace.notSent")} />
              <div className="thread-start-failure-actions">
                {startFailure.text && (
                  <Button
                    size="sm"
                    onClick={() => {
                      setDraft(startFailure.text ?? "");
                      clearTurnStartFailure(conversationId);
                    }}
                  >
                    {t("workspace.putBack")}
                  </Button>
                )}
                <Button size="sm" variant="ghost" onClick={() => clearTurnStartFailure(conversationId)}>
                  {t("ui.dismiss")}
                </Button>
              </div>
            </div>
          )}
        </div>
      </div>
      <div className="thread-jump-slot">
        {away && (
          <button
            type="button"
            className="thread-jump"
            onClick={() => {
              const el = scrollRef.current;
              if (el) el.scrollTop = el.scrollHeight;
              stickRef.current = true;
              setAway(false);
            }}
          >
            <ArrowDown size={13} aria-hidden />
            {t(generating ? "workspace.jumpReply" : "workspace.jumpLatest")}
          </button>
        )}
      </div>

      <Composer
        draft={draft}
        onDraft={setDraft}
        onSend={send}
        onStop={() => void stopTurn(conversationId)}
        generating={generating}
        stopping={turn?.stopping ?? false}
        blocked={stopped ? t("workspace.blockedStop") : !selected ? t(noModels ? "workspace.blockedConnect" : "workspace.blockedChoose") : null}
        modelLabel={selected ? `${selected.info.display_name} · ${selected.account_name}` : null}
      />
    </>
  );
}

/** Seconds since a reply was requested. Appears only once the wait is noticeable. */
function Elapsed({ since }: { since: number }) {
  const t = useT();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const seconds = Math.floor((now - since) / 1000);
  if (seconds < 3) return null;
  return <span className="faint num">{seconds < 60 ? t("workspace.elapsedS", { s: seconds }) : t("workspace.elapsedMin", { m: Math.floor(seconds / 60), s: seconds % 60 })}</span>;
}

// ---- composer -------------------------------------------------------------------

interface ComposerProps {
  draft: string;
  onDraft: (text: string) => void;
  onSend: () => void;
  onStop: () => void;
  generating: boolean;
  stopping: boolean;
  /** Why sending is impossible right now, if it is. */
  blocked: string | null;
  modelLabel: string | null;
}

function Composer({ draft, onDraft, onSend, onStop, generating, stopping, blocked, modelLabel }: ComposerProps) {
  const t = useT();
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [draft]);

  useEffect(() => {
    if (!generating) ref.current?.focus();
  }, [generating]);

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      onSend();
    }
  };

  return (
    <div className="composer">
      <div className="composer-box">
        <textarea
          ref={ref}
          className="composer-input"
          rows={1}
          value={draft}
          onChange={(e) => onDraft(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={blocked ?? t("workspace.composerPlaceholder")}
          aria-label={t("workspace.message")}
          disabled={blocked !== null && !generating}
        />
        {generating ? (
          <Button variant="danger-quiet" icon={CircleStop} onClick={onStop} busy={stopping} title={t("workspace.stopTitle")}>
            {t("workspace.stop")}
          </Button>
        ) : (
          <Button variant="primary" icon={Send} onClick={onSend} disabled={blocked !== null || draft.trim() === ""}>
            {t("workspace.send")}
          </Button>
        )}
      </div>
      <div className="composer-foot faint">
        {blocked ? <span className="tone-warn">{blocked}</span> : <span className="truncate">{t("workspace.nextReplyFrom", { model: modelLabel ?? "" })}</span>}
        <span>{t("workspace.storedNeutral")}</span>
      </div>
    </div>
  );
}
