/** One conversation: messages, the way back to the end, and the message box. */
import { ArrowDown, MessageCircle } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMutation, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { Button, EmptyState, Skeleton, Spinner, cx } from "@/components/ui";
import { LoadProblem } from "@/components/LoadProblem";
import { useAnnounce } from "@/components/Announcer";
import { api } from "@/lib/api";
import { chatApi, type ChatMessage, type ChatPage } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { useEmergencyStop, useEmployeeProfile, useRun } from "@/lib/queries";
import { runFinished } from "@/lib/work";
import { toast } from "@/lib/toast";
import { recordings, useVoiceMessages } from "@/features/voice/recordings";
import type { Attachment } from "@/lib/api-attachments";
import { useSpeakNew } from "@/features/voice/useSpeech";
import { DraftBubble, EndedSilently, HeldNotice, ReplyLine } from "./Answers";
import { EmployeePlanNote } from "@/features/chatgpt-sign-in";
import { FirstJobs } from "@/features/first-run/FirstJobs";
import { clearStarter, starterFor } from "@/lib/starter";
import { RememberDialog, RememberLine, useChatLessons } from "@/features/learned/RememberMessage";
import { rememberable, workBefore } from "@/lib/remember";
import { RunStatus } from "@/features/run-status/RunStatus";
import { SpendCheckIns, useSpendCheckIns } from "@/features/spend-check-in/SpendCheckIns";
import { QuoteDraft, QuoteSelection, heldUnread, useQuote } from "@/features/chat-tools";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { ChatComposer } from "./ChatComposer";
import { FirstMessages } from "./FirstMessages";
import { withChoice } from "./openers";
import { useChatPages, useSendMessage } from "./data";
import { MessageBubble, OutgoingBubble } from "./MessageBubble";
import { plainPreview, shownBody, type Person } from "./people";
import { PersonAvatar } from "./PersonAvatar";
import { QueuedLine } from "./Queued";
import { deliveriesOf, endedSilently, heldOf, queuedOf, repliesOf, underWay, withoutPlainAnswers } from "./replies";
import { useDraft } from "./stored";
import { lastIncoming, messagesOf, threadItems, timeLabel, READ_NOTHING } from "./thread";
import { useThreadScroll } from "./useThreadScroll";
import { questionState, withRuns } from "./work";
import { FinishedRun, LiveWork, WaitingForReplies } from "./WorkLines";

export function Conversation({ person: p, people }: { person: Person; people: readonly Person[] }) {
  const t = useT();
  const client = useQueryClient();
  const announce = useAnnounce();
  const pages = useChatPages(p.employee_id);
  const stop = useEmergencyStop();
  const [draft, setDraft] = useDraft(p.employee_id);
  const { outgoing, send, drop } = useSendMessage(p.employee_id);
  const messages = useMemo(() => messagesOf(pages.data?.pages), [pages.data]);
  const voices = useVoiceMessages(p.employee_id);
  useSpeakNew(
    p.employee_id,
    useMemo(() => messages.filter((m) => m.author.type === "employee").map((m) => ({ id: m.id, at: m.created_at, text: shownBody(m.body, false) })), [messages]),
  );

  // Where the "new" line goes is decided when the conversation opens and stays put after that.
  const opened = useRef<string | null | undefined>(undefined);
  const newest = pages.data?.pages[0];
  // A cached page may be older than what is unread, so wait for the one being fetched.
  if (opened.current === undefined && newest && !pages.isFetching) opened.current = newest.unread > 0 ? (newest.last_read_message_id ?? (newest.has_more ? null : READ_NOTHING)) : null;
  const profile = useEmployeeProfile(p.employee_id);
  const live = useRun(p.activity.presence === "idle" ? null : p.activity.run_id);
  const older = pages.hasNextPage;
  const replies = useMemo(() => repliesOf(pages.data?.pages), [pages.data]);
  const deliveries = useMemo(() => deliveriesOf(pages.data?.pages), [pages.data]);
  const answers = useMemo(() => new Map(replies.map((r) => [r.message_id, r])), [replies]);
  const answering = replies.findLast((r) => r.state === "working") ?? null;
  const reply = underWay(replies);
  const held = heldOf(deliveries);
  const queued = useMemo(() => queuedOf(pages.data?.pages), [pages.data]);
  const silent = held ? null : endedSilently(messages, replies);
  const items = useMemo(() => {
    const ended = withoutPlainAnswers(profile.data?.recent_runs ?? [], replies).filter((r) => runFinished(r.status) && r.id !== p.activity.run_id);
    return withRuns(threadItems(messages, opened.current ?? null), pages.isSuccess ? ended : [], older);
  }, [messages, replies, profile.data, p.activity.run_id, pages.isSuccess, older]);

  // One line says why work stands still: the question about money, or else what is recorded about the work.
  const taskId = p.activity.task_id ?? profile.data?.recent_runs[0]?.task_id ?? null;
  const asksAboutMoney = useSpendCheckIns([p.companyId]).some((c) => c.task === taskId);
  const showStatus = !p.retired && !held && !silent && !asksAboutMoney && p.activity.presence !== "working" && p.activity.presence !== "waiting_for_you";

  const last = messages[messages.length - 1];
  const scroll = useThreadScroll(messages[0]?.id, `${last?.id}:${outgoing.length}:${p.activity.presence}`);

  // ---- read state: only what the owner can actually see counts as read
  const incoming = lastIncoming(messages);
  const marked = useRef<string | null>(null);
  const unread = p.unread > 0 || (newest?.unread ?? 0) > 0;
  const { atEnd } = scroll;
  // Marked unread while open, it stays unread until the owner leaves. Opening it ends a hold from the list.
  useEffect(() => {
    heldUnread.set(p.employee_id, null);
    return () => heldUnread.set(p.employee_id, null);
  }, [p.employee_id]);
  const { mutate: markRead } = useMutation({
    mutationFn: (upto: string) => chatApi.markRead(p.employee_id, upto),
    onSuccess: (left, upto) => {
      client.setQueryData<InfiniteData<ChatPage, string | null>>(queryKeys.teamChatPage(p.employee_id), (d) => d && { ...d, pages: d.pages.map((x, i) => (i === 0 ? { ...x, unread: left, last_read_message_id: upto } : x)) });
      void client.invalidateQueries({ queryKey: queryKeys.teamChatList });
    },
    // Not marked: it stays unread and is tried again at the next chance.
    onError: () => (marked.current = null),
  });
  useEffect(() => {
    const mark = () => {
      if (!incoming || !unread || !atEnd || heldUnread.get(p.employee_id) || marked.current === incoming.id || document.visibilityState !== "visible" || !document.hasFocus()) return;
      marked.current = incoming.id;
      markRead(incoming.id);
    };
    mark();
    window.addEventListener("focus", mark);
    document.addEventListener("visibilitychange", mark);
    return () => {
      window.removeEventListener("focus", mark);
      document.removeEventListener("visibilitychange", mark);
    };
  }, [incoming, unread, atEnd, markRead, p.employee_id]);

  // ---- new messages are spoken once, as plain text
  const spoken = useRef<number | null>(null);
  useEffect(() => {
    if (!pages.data) return;
    const before = spoken.current;
    spoken.current = last?.seq ?? 0;
    if (before === null) return;
    const fresh = messages.filter((m) => m.seq > before && m.author.type !== "owner");
    const latest = fresh[fresh.length - 1];
    if (latest) announce(fresh.length > 1 ? t("chat.saidMany", { name: p.name, count: fresh.length }) : t("chat.said", { name: p.name, text: plainPreview(latest.body).slice(0, 300) }));
  }, [messages, last, pages.data, announce, p.name, t]);

  const { isFetchingNextPage, fetchNextPage } = pages;
  const olderMark = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = olderMark.current;
    if (!el || !older || isFetchingNextPage || pages.isFetchNextPageError) return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && void fetchNextPage(), { root: scroll.scroller.current, rootMargin: "400px 0px 0px" });
    observer.observe(el);
    return () => observer.disconnect();
  }, [older, isFetchingNextPage, pages.isFetchNextPageError, fetchNextPage, scroll.scroller, messages.length]);

  const halt = useMutation({
    // An answer to a message is stopped as such: messages behind it are then held, not sent.
    mutationFn: async (runId: string | null) => {
      if (reply) await chatApi.stop(p.employee_id);
      else if (runId) await api.workStop(runId);
    },
    onSuccess: () => toast("success", t("chat.stopping", { name: p.name }), t("chat.stoppingDetail")),
    onError: (e) => toast("error", t("chat.stopFailed", { name: p.name }), e),
  });
  const working = p.activity.presence === "working";
  const runId = p.activity.run_id;

  const box = useRef<HTMLTextAreaElement>(null);
  const answer = useCallback(() => box.current?.focus(), []);
  const [quote, setQuote] = useQuote(p.employee_id);
  const quoteThis = useCallback(
    (q: ChatQuote) => {
      setQuote(q);
      box.current?.focus();
    },
    [setQuote],
  );
  const { scroller } = scroll;
  const openQuoted = useCallback(
    (id: string) => {
      const source = scroller.current?.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(id)}"]`);
      if (source) source.scrollIntoView({ block: "center" });
      else toast("info", t("chatTools.quotedNotLoaded"));
    },
    [scroller, t],
  );
  const quoted = quote ? messages.find((m) => m.id === quote.message_id) : undefined;
  // The owner's own messages about finished work can become a lesson, only by pressing the button.
  const lessons = useChatLessons(p.employee_id, !p.retired).data;
  const remember = useMemo(() => rememberable(lessons, messages), [lessons, messages]);
  const [remembering, setRemembering] = useState<ChatMessage | null>(null);
  // Set by the guided start: a welcome from the app and three first jobs.
  const starter = useMemo(() => starterFor(p.employee_id), [p.employee_id]);
  // Everyone else gets three first messages that suit their job, while they can work.
  const status = profile.data?.employee.status;
  const suggests = !p.retired && status !== undefined && status !== "retired" && status !== "suspended";
  const chosen = useRef<string | null>(null);
  const choose = (text: string) => {
    setDraft(withChoice(draft, text, chosen.current));
    chosen.current = text;
    box.current?.focus();
  };

  const submit = (text: string, withQuote: ChatQuote | null, recording: Attachment | null) => {
    clearStarter(p.employee_id);
    scroll.toEnd();
    void send(text, withQuote, recording);
  };

  return (
    <div className="conversation">
      <h1 className="sr-only">{t("chat.chatWith", { name: p.name })}</h1>
      <div className="conversation-scroll" ref={scroll.scroller} onScroll={scroll.onScroll} tabIndex={-1}>
        <div className="conversation-column" ref={scroll.content} role="log" aria-label={t("chat.messages")} aria-live="off">
          {pages.isPending && <Skeleton lines={4} />}
          {pages.error && messages.length === 0 && <LoadProblem error={pages.error} title={t("chat.loadFailed")} onRetry={() => void pages.refetch()} />}
          {older && (
            <div className="conversation-older" ref={olderMark}>
              {isFetchingNextPage ? (
                <Spinner label={t("chat.loadingOlder")} />
              ) : (
                <Button size="sm" variant="ghost" onClick={() => void fetchNextPage()}>
                  {t("chat.loadOlder")}
                </Button>
              )}
            </div>
          )}
          {pages.isSuccess && items.length === 0 && outgoing.length === 0 && p.activity.presence === "idle" && (starter ? <FirstJobs starter={starter} onChoose={choose} /> : <Opening person={p} onChoose={suggests ? choose : null} />)}

          {items.map((item) => (
            <div key={item.key} className={cx("thread-item", `thread-${item.type}`)} data-key={item.type === "message" ? item.key : undefined}>
              {item.type === "time" ? (
                <p className="thread-stamp">
                  <time dateTime={item.at}>{timeLabel(item.at)}</time>
                </p>
              ) : item.type === "run" ? (
                <FinishedRun run={item.run} answer={replies.some((r) => r.run_id === item.run.id)} />
              ) : item.type === "new" ? (
                <p className="thread-mark">{t("chat.newMessages")}</p>
              ) : (
                <>
                  <MessageBubble message={item.message} name={p.name} first={item.first} last={item.last} question={questionState(item.message, messages)} onAnswer={answer} employeeId={p.employee_id} onQuote={p.retired ? null : quoteThis} onOpenQuoted={openQuoted} reply={answers.get(item.message.id) ?? null} recording={voices.get(item.message.id) ?? null} companyId={p.companyId} onRemember={!p.retired && remember.get(item.message.id) === "offer" ? setRemembering : null} />
                  {!p.retired && (remember.get(item.message.id) === "ask" || remember.get(item.message.id) === "done") && !queued.has(item.message.id) && <RememberLine done={remember.get(item.message.id) === "done"} onRemember={() => setRemembering(item.message)} />}
                  {!p.retired && queued.has(item.message.id) && <QueuedLine employeeId={p.employee_id} name={p.name} item={queued.get(item.message.id)!} />}
                </>
              )}
            </div>
          ))}

          {outgoing.map((m) => (
            <OutgoingBubble
              key={m.key}
              message={m}
              onRetry={() => {
                drop(m.key);
                submit(m.text, m.quote, m.recording);
              }}
              onPutBack={() => {
                drop(m.key);
                setDraft([m.text, draft].filter(Boolean).join("\n\n"));
                if (m.quote) setQuote(m.quote);
                if (m.recording) recordings.set(p.employee_id, m.recording);
              }}
            />
          ))}

          {held && !p.retired && <HeldNotice key={held.needs} employeeId={p.employee_id} name={p.name} held={held} />}
          {silent && <EndedSilently name={p.name} reply={silent} />}
          {answering?.path === "cli" && <DraftBubble key={answering.id} employeeId={p.employee_id} reply={answering} fresh={pages.isFetchedAfterMount} />}
          {/* While they work, the line below already says so; a waiting answer says what for. */}
          {reply && !held && (reply.state === "waiting" || p.activity.presence === "idle") && <ReplyLine employeeId={p.employee_id} name={p.name} reply={reply} />}
          <LiveWork person={p} detail={live.data} explained={asksAboutMoney || (showStatus && p.activity.run_id !== null)} />
          {showStatus && <RunStatus employeeId={p.employee_id} showWorking={false} showFinished={false} />}
          {taskId && !p.retired && <SpendCheckIns companyId={p.companyId} taskId={taskId} />}
        </div>
      </div>

      {remembering && <RememberDialog key={remembering.id} message={remembering} work={workBefore(lessons, remembering)} employeeId={p.employee_id} name={p.name} onClose={() => setRemembering(null)} />}
      {!p.retired && <QuoteSelection container={scroller} onQuote={quoteThis} />}

      <div className="conversation-foot">
        {scroll.away && (
          <button type="button" className={cx("jump-latest", unread && "has-new")} onClick={() => scroll.toEnd(true)} aria-label={t("chat.jumpLatest")} title={t("chat.jumpLatest")}>
            <ArrowDown size={18} aria-hidden />
          </button>
        )}
        <WaitingForReplies person={p} people={people} />
        {quote && !p.retired && <QuoteDraft quote={quote} author={quoted?.author.type === "owner" ? t("chatTools.you") : p.name} onRemove={() => setQuote(null)} />}
        <ChatComposer
          conversationId={p.employee_id}
          boxRef={box}
          name={p.name}
          draft={draft}
          onDraft={setDraft}
          onSend={(text) => {
            // Sent at once also while they work: they read it at their next step or when free, and until then it can be changed.
            submit(text, quote, recordings.take(p.employee_id));
            setQuote(null);
          }}
          sendLabel={t("chat.send")}
          closed={p.retired ? t("chat.hasLeft", { name: p.name }) : null}
          note={stop.data?.engaged ? t("chat.stopEngaged", { name: p.name }) : null}
          onStop={
            working && (runId || reply)
              ? () => {
                  // Nothing runs while an answer waits, so there is nothing to stop: say what it waits for.
                  if (reply?.state === "waiting") toast("info", t("chat.nothingRuns"), t(reply.waits_for === "approval" ? "chat.stopApproval" : reply.waits_for === "no_model" ? "chat.stopNoModel" : "chat.stopWaiting", { name: p.name }));
                  else halt.mutate(runId);
                }
              : null
          }
          stopping={halt.isPending}
        />
        {!p.retired && <EmployeePlanNote employeeId={p.employee_id} name={p.name} profile={profile.data} />}
      </div>
    </div>
  );
}

/** Before the first message: who this is, in one line, and three messages to begin with. */
function Opening({ person: p, onChoose }: { person: Person; onChoose: ((text: string) => void) | null }) {
  const t = useT();
  return (
    <div className="conversation-opening">
      <PersonAvatar id={p.employee_id} name={p.name} size="xl" />
      <EmptyState title={t("chat.openingTitle", { name: p.name })}>
        <p>{t("chat.openingBody", { title: p.title, company: p.companyName })}</p>
      </EmptyState>
      {onChoose && <FirstMessages title={p.title} onChoose={onChoose} />}
    </div>
  );
}

export function NoConversation({ title, body, action }: { title: string; body: string; action?: ReactNode }) {
  return (
    <div className="conversation-none">
      <EmptyState icon={MessageCircle} title={title} actions={action}>
        <p>{body}</p>
      </EmptyState>
    </div>
  );
}
