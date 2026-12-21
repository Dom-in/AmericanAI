/** One conversation: its messages, the model in use, streaming replies, stop and retry. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, Sparkles } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useAppActions } from "@/app/actions";
import { useAnnounce } from "@/components/Announcer";
import { Badge, Button, EmptyState, ErrorState, Skeleton, Spinner } from "@/components/ui";
import { api, type ConversationThread, type ModelEntry, type ReplyMeta } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { findModel, isSelectable } from "@/lib/models";
import { useConversationThread, useEmergencyStop, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { clearTurnStartFailure, startTurn, stopTurn, useActiveTurn, useTurnStartFailure } from "@/lib/turns";
import { RichReply } from "@/features/chat/rich/RichReply";
import { ModelPicker } from "./ModelPicker";
import { rich } from "@/components/RichText";
import { ChatGptPlanNote } from "@/features/chatgpt-sign-in";
import { useAttachments, useConversationFiles } from "@/features/attachments/useAttachments";
import { attachmentsApi } from "@/lib/api-attachments";
import type { DraftFile } from "@/lib/attachments";
import { ConverseButton } from "@/features/voice/ConverseButton";
import { useVoiceSettings } from "@/features/voice/data";
import { dropKeptWords, joinWords, keepWords, keptWords } from "@/features/voice/talk";
import { recordings } from "@/features/voice/recordings";
import { useSpeakLive, useSpeakNew } from "@/features/voice/useSpeech";
import { useTalk } from "@/features/voice/useTalk";
import { MessageView, messageText } from "./MessageView";
import { Composer } from "./Composer";
import { shownBody } from "@/features/chat/people";

// ---- thread -------------------------------------------------------------------

export function ThreadView({ conversationId }: { conversationId: string }) {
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
  const [draft, setDraft] = useState(() => keptWords(conversationId));
  useEffect(() => dropKeptWords(conversationId), [conversationId]);

  const conversation = thread.data?.conversation;
  const messages = thread.data?.messages ?? [];
  useSpeakLive(conversationId, turn?.text ?? null);
  useSpeakNew(
    conversationId,
    useMemo(
      () => (thread.data?.messages ?? []).filter((m) => m.role === "assistant").map((m) => ({ id: m.id, at: m.created_at, text: m.error || m.reply?.cancelled ? null : shownBody(messageText(m), false) })),
      [thread.data],
    ),
  );
  const allModels = useMemo(() => models.data ?? [], [models.data]);
  const stored = findModel(allModels, conversation?.account_id ?? null, conversation?.model_id ?? null);
  const selected = stored && isSelectable(stored) ? stored : undefined;
  const staleLabel = !selected && conversation?.model_id ? conversation.model_id : null;
  const stopped = stop.data?.engaged ?? false;
  const generating = turn !== undefined;
  const attachments = useAttachments(
    selected ? { key: [conversationId, selected.account_id, selected.info.model_id], run: (ids) => attachmentsApi.check(ids, selected.account_id, selected.info.model_id, conversationId) } : null,
  );
  const sentFiles = useConversationFiles(conversationId);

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

  const begin = (text: string | null, files: readonly DraftFile[] = []) => {
    if (!selected || generating) return;
    stickRef.current = true;
    setAway(false);
    void startTurn(client, { conversationId, text, accountId: selected.account_id, accountName: selected.account_name, modelId: selected.info.model_id, files, olderFilesOk: attachments.olderFilesOk });
  };

  const canSend = attachments.canSend && selected !== undefined && !generating && !stopped;
  const send = (written = draft) => {
    const text = written.trim();
    if ((!text && attachments.ids.length === 0) || !canSend) return;
    setDraft("");
    const voice = text ? recordings.take(conversationId) : null;
    begin(text, [...attachments.files.filter((f) => f.attachment), ...(voice ? [{ key: voice.id, name: voice.name, size: voice.size_bytes, state: "ready" as const, attachment: voice }] : [])]);
    attachments.sent();
  };

  const checkFirst = useVoiceSettings().data?.check_before_sending ?? false;
  const speech = useTalk({
    // Words added to a message that was already begun are never sent by themselves.
    onWords: (words, { send: wanted, recording }) => {
      if (recording) recordings.set(conversationId, recording);
      if (wanted && !checkFirst && !recordings.get(conversationId) && draft.trim() === "" && canSend) send(words);
      else setDraft(joinWords(draft, words));
    },
    onLeft: (words, recording) => {
      if (recording) recordings.set(conversationId, recording);
      keepWords(conversationId, words);
    },
    busy: generating,
    stopping: turn?.stopping ?? false,
  });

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
        <ConverseButton conversationId={conversationId} disabled={stopped || !selected} />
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
            return <MessageView key={m.id} message={m} files={sentFiles.get(m.id)} switchedFrom={switched} onRegenerate={isLast && canRegenerate ? () => begin(null) : undefined} />;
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
                  <RichReply text={shownBody(turn.text, false)} streaming />
                </div>
              )}
            </article>
          )}

          {startFailure && (
            <div className="thread-start-failure">
              <ErrorState error={startFailure.error} title={t(startFailure.error.code === "permission_denied" ? "workspace.notSentStop" : "workspace.notSent")} />
              <div className="thread-start-failure-actions">
                {(startFailure.text || startFailure.files.length > 0) && (
                  <Button
                    size="sm"
                    onClick={() => {
                      setDraft(startFailure.text ?? "");
                      const voice = startFailure.files.find((f) => f.attachment?.kind === "voice")?.attachment;
                      if (voice) recordings.set(conversationId, voice);
                      attachments.restore(startFailure.files.filter((f) => f.attachment?.kind !== "voice"));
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

      <Composer conversationId={conversationId}
        draft={draft}
        onDraft={setDraft}
        onSend={() => send()}
        speech={speech}
        onStop={() => void stopTurn(conversationId)}
        generating={generating}
        stopping={turn?.stopping ?? false}
        blocked={stopped ? t("workspace.blockedStop") : !selected ? t(noModels ? "workspace.blockedConnect" : "workspace.blockedChoose") : null}
        attachments={attachments}
        modelLabel={selected ? `${selected.info.display_name} · ${selected.account_name}` : null}
      />
      <ChatGptPlanNote accountId={selected?.account_id ?? null} />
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
