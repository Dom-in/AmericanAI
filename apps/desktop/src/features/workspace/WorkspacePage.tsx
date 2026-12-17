import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, CircleStop, MessageSquarePlus, Pencil, Send, Sparkles, Trash2 } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { NavLink, useNavigate, useParams } from "react-router";
import { useAppActions } from "@/app/actions";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Field, IconButton, Skeleton, Spinner, cx } from "@/components/ui";
import { api, type Conversation, type ConversationThread, type ModelEntry, type ReplyMeta } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { findModel, isSelectable } from "@/lib/models";
import { useConversationThread, useConversations, useEmergencyStop, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { clearTurnStartFailure, startTurn, stopTurn, useActiveTurn, useTurnStartFailure } from "@/lib/turns";
import { Markdown } from "./Markdown";
import { MessageView } from "./MessageView";
import { ModelPicker } from "./ModelPicker";

export function WorkspacePage() {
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
    <div className="workspace">
      <ConversationList conversations={conversations.data} loading={conversations.isPending} error={conversations.error} activeId={conversationId} onNew={() => void actions.newConversation()} />
      <section className="thread-pane" aria-label="Conversation">
        {conversationId ? (
          <ThreadView key={conversationId} conversationId={conversationId} />
        ) : conversations.isPending ? (
          <Skeleton />
        ) : (
          <div className="thread-empty">
            <EmptyState
              icon={Sparkles}
              title="Start a conversation"
              actions={
                <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
                  New conversation
                </Button>
              }
            >
              <p>Chat with any model your accounts offer. The model and account can be changed between any two messages: the thread is stored in a provider-neutral form and simply continues.</p>
            </EmptyState>
          </div>
        )}
      </section>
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
    onError: (e) => toast("error", "Conversation could not be deleted", e.message),
  });

  return (
    <aside className="conv-list" aria-label="Conversations">
      <div className="conv-list-head">
        <h2>Conversations</h2>
        <IconButton icon={MessageSquarePlus} label="New conversation (Ctrl+N)" onClick={onNew} />
      </div>
      <div className="conv-list-scroll">
        {loading && <Skeleton lines={4} />}
        {error && <ErrorState compact error={error} />}
        {conversations && conversations.length === 0 && <p className="conv-list-empty faint">No conversations yet.</p>}
        <ul>
          {conversations?.map((c) => (
            <li key={c.id} className="conv-row">
              <NavLink to={`/workspace/${c.id}`} className={({ isActive }) => cx("conv-item", isActive && "is-active")}>
                <span className="truncate conv-title">{c.title}</span>
                <span className="faint truncate conv-meta">
                  {c.message_count === 0 ? "empty" : formatRelative(c.updated_at)}
                  {c.model_id ? ` · ${c.model_id}` : ""}
                </span>
              </NavLink>
              <span className="conv-actions">
                <IconButton icon={Pencil} label={`Rename ${c.title}`} size={13} onClick={() => setRenaming(c)} />
                <IconButton icon={Trash2} label={`Delete ${c.title}`} size={13} onClick={() => setDeleting(c)} />
              </span>
            </li>
          ))}
        </ul>
      </div>
      {renaming && <RenameDialog conversation={renaming} onClose={() => setRenaming(null)} />}
      <ConfirmDialog open={deleting !== null} onClose={() => setDeleting(null)} onConfirm={() => deleting && remove.mutate(deleting)} title="Delete this conversation?" confirmLabel="Delete" danger busy={remove.isPending}>
        <p>
          <strong>{deleting?.title}</strong> and all of its messages will be deleted. This cannot be undone.
        </p>
        <p>Usage already recorded for its requests stays in Analytics.</p>
      </ConfirmDialog>
    </aside>
  );
}

function RenameDialog({ conversation, onClose }: { conversation: Conversation; onClose: () => void }) {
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
      title="Rename conversation"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="rename-form" busy={rename.isPending} disabled={!title.trim()}>
            Rename
          </Button>
        </>
      }
    >
      <form id="rename-form" className="form" onSubmit={submit}>
        <Field label="Title" error={rename.error?.message}>
          {(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} autoFocus maxLength={120} {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}

// ---- thread -------------------------------------------------------------------

function ThreadView({ conversationId }: { conversationId: string }) {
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
    onError: (e) => toast("error", "The model could not be changed", e.message),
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
        <ErrorState error={thread.error ?? new Error("Conversation not found")} title="This conversation could not be opened" onRetry={() => void thread.refetch()} />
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
        <div className="thread-column">
          {messages.length === 0 && !turn && (
            <div className="thread-start">
              {noModels ? (
                <EmptyState
                  icon={Sparkles}
                  title="No model to talk to yet"
                  actions={
                    <>
                      <Button variant="primary" onClick={actions.openAddAccount}>
                        Add an account
                      </Button>
                      <Button onClick={() => void actions.addMockAccount()}>Use the offline mock provider</Button>
                    </>
                  }
                >
                  <p>Connect an account and its models appear in the picker above. The mock provider works without a key or a network connection; its replies are scripted echoes, labelled as mock output.</p>
                </EmptyState>
              ) : (
                <EmptyState icon={Sparkles} title="Ask something">
                  <p>
                    {selected ? (
                      <>
                        The first reply will come from <strong>{selected.info.display_name}</strong> via {selected.account_name}. You can switch model before any later message.
                      </>
                    ) : (
                      "Choose a model above to begin."
                    )}
                  </p>
                  {selected?.provider === "mock" && <p>This is the mock provider: it echoes your message back and is not an AI model.</p>}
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
            <article className="msg msg-user is-pending" aria-label="You">
              <header className="msg-head">
                <span className="msg-author">You</span>
                <span className="faint">sending</span>
              </header>
              <div className="msg-body msg-plain selectable">{turn.pendingUserText}</div>
            </article>
          )}

          {turn && (
            <article className="msg msg-assistant is-streaming" aria-label={`Reply from ${turn.modelId}`} aria-busy>
              <header className="msg-head">
                <span className="msg-author">{turn.modelId}</span>
                <span className="faint">{turn.accountName}</span>
                {selected?.provider === "mock" && <Badge tone="warn">Mock output</Badge>}
                <Spinner label={turn.stopping ? "Stopping" : turn.text ? "Generating" : "Waiting for the first token"} />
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
              <ErrorState error={startFailure.error} title={startFailure.error.code === "permission_denied" ? "Not sent: the emergency stop is engaged" : "The message was not sent"} />
              <div className="thread-start-failure-actions">
                {startFailure.text && (
                  <Button
                    size="sm"
                    onClick={() => {
                      setDraft(startFailure.text ?? "");
                      clearTurnStartFailure(conversationId);
                    }}
                  >
                    Put my message back in the box
                  </Button>
                )}
                <Button size="sm" variant="ghost" onClick={() => clearTurnStartFailure(conversationId)}>
                  Dismiss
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
            {generating ? "Jump to the reply being written" : "Jump to latest"}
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
        blocked={stopped ? "The emergency stop is engaged. Release it to send messages." : !selected ? (noModels ? "Connect an account to send messages." : "Choose a model to send messages.") : null}
        modelLabel={selected ? `${selected.info.display_name} · ${selected.account_name}` : null}
      />
    </>
  );
}

/** Seconds since a reply was requested. Appears only once the wait is noticeable. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const seconds = Math.floor((now - since) / 1000);
  if (seconds < 3) return null;
  return <span className="faint num">{seconds < 60 ? `${seconds} s` : `${Math.floor(seconds / 60)} min ${seconds % 60} s`}</span>;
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
          placeholder={blocked ?? "Message. Enter to send, Shift+Enter for a new line."}
          aria-label="Message"
          disabled={blocked !== null && !generating}
        />
        {generating ? (
          <Button variant="danger-quiet" icon={CircleStop} onClick={onStop} busy={stopping} title="Stop generating (Esc)">
            Stop
          </Button>
        ) : (
          <Button variant="primary" icon={Send} onClick={onSend} disabled={blocked !== null || draft.trim() === ""}>
            Send
          </Button>
        )}
      </div>
      <div className="composer-foot faint">
        {blocked ? <span className="tone-warn">{blocked}</span> : <span className="truncate">Next reply from {modelLabel}</span>}
        <span>Stored in provider-neutral form; switch model at any time.</span>
      </div>
    </div>
  );
}
