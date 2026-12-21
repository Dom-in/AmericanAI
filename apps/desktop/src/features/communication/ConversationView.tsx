/** One conversation of the record: who is in it, what was written, and a message box where one can write. */
import { Archive, ArchiveRestore, ArrowLeft, ArrowRight, Copy, FileText, Link2, Pencil } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { Link, useNavigate } from "react-router";
import { SentAt } from "@/components/SentAt";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, IconButton, Skeleton, Spinner, cx } from "@/components/ui";
import { ChatComposer } from "@/features/chat/ChatComposer";
import { shownBody } from "@/features/chat/people";
import { RichReply } from "@/features/chat/rich/RichReply";
import { drafts, useDraft, withDraft } from "@/features/chat/stored";
import { threadItems, timeLabel } from "@/features/chat/thread";
import { useThreadScroll } from "@/features/chat/useThreadScroll";
import { RulesLinks } from "@/features/permissions/RulesLink";
import type { ChatMessage, ChatMessageKind } from "@/lib/api-chat";
import type { RecordCompany, RecordConversation } from "@/lib/api-communication";
import { copyText } from "@/lib/clipboard";
import { formatClock } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { useEmergencyStop } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { useArchiveChannel, useMarkRead, usePost, useThread } from "./data";
import { employeesIn, isMe, messagesIn, nameOf, titleOf, unreached, type Me, type People } from "./logic";
import { RecordMark } from "./RecordColumn";

interface Props {
  channelId: string;
  /** Open at this message instead of the newest. */
  at: string | null;
  companies: readonly RecordCompany[];
  people: People;
  me: Me;
  onEdit: (channel: RecordConversation) => void;
}

/** Kinds that need no name above the text. */
const UNNAMED: ReadonlySet<ChatMessageKind> = new Set<ChatMessageKind>(["chat", "system_notice", "announcement"]);

export function ConversationView({ channelId, at, companies, people, me, onEdit }: Props) {
  const t = useT();
  const navigate = useNavigate();
  const thread = useThread(channelId, at);
  const messages = useMemo(() => messagesIn(thread.data?.pages), [thread.data]);
  const items = useMemo(() => threadItems(messages, null), [messages]);
  const c = thread.data?.pages[0]?.conversation;
  const last = messages[messages.length - 1];
  const scroll = useThreadScroll(messages[0]?.id, last?.id, at === null);
  const { scroller, atEnd } = scroll;
  // Opened in the middle: newer messages than those shown may exist.
  const newer = thread.hasPreviousPage;

  // Opened from a search: go to the message once, when it is there.
  const gone = useRef(false);
  const loaded = messages.length > 0;
  useEffect(() => {
    if (!at || gone.current || !loaded) return;
    gone.current = true;
    scroller.current?.querySelector(`[data-key="${CSS.escape(at)}"]`)?.scrollIntoView({ block: "center" });
  }, [at, loaded, scroller]);

  // ---- only what can be seen counts as read; a person's own chat is marked in Chat
  const { mutate: markRead } = useMarkRead(channelId);
  const marked = useRef<string | null>(null);
  const unread = (c?.unread ?? 0) > 0 && !c?.chat_with;
  const lastId = last?.id;
  useEffect(() => {
    const mark = () => {
      if (!lastId || !unread || !atEnd || newer || marked.current === lastId || document.visibilityState !== "visible" || !document.hasFocus()) return;
      marked.current = lastId;
      // Not marked: it stays unread and is tried again at the next chance.
      markRead(lastId, { onError: () => (marked.current = null) });
    };
    mark();
    window.addEventListener("focus", mark);
    document.addEventListener("visibilitychange", mark);
    return () => {
      window.removeEventListener("focus", mark);
      document.removeEventListener("visibilitychange", mark);
    };
  }, [lastId, unread, atEnd, newer, markRead]);

  if (thread.isPending)
    return (
      <div className="conversation-none">
        <Skeleton lines={4} />
      </div>
    );
  if (!c)
    return (
      <div className="conversation-none">
        <LoadProblem error={thread.error} title={t("chat.loadFailed")} onRetry={() => void thread.refetch()} />
      </div>
    );

  return (
    <div className="conversation">
      <Head conversation={c} companies={companies} people={people} me={me} onEdit={() => onEdit(c)} />
      <div className="conversation-scroll" ref={scroller} onScroll={scroll.onScroll} tabIndex={-1}>
        <div className="conversation-column" ref={scroll.content} role="log" aria-label={t("chat.messages")} aria-live={at ? "off" : "polite"}>
          {thread.hasNextPage && (
            <div className="conversation-older">
              {thread.isFetchingNextPage ? (
                <Spinner label={t("chat.loadingOlder")} />
              ) : (
                <Button size="sm" variant="ghost" onClick={() => void thread.fetchNextPage()}>
                  {t("chat.loadOlder")}
                </Button>
              )}
            </div>
          )}
          {messages.length === 0 && (
            <div className="conversation-opening">
              <p className="muted">{t(c.can_write ? "communication.writeFirst" : "communication.nothingYet")}</p>
            </div>
          )}
          {items.map((item) => (
            <div key={item.key} className={cx("thread-item", `thread-${item.type}`, item.key === at && "is-found")} data-key={item.type === "message" ? item.key : undefined}>
              {item.type === "time" ? (
                <p className="thread-stamp">
                  <time dateTime={item.at}>{timeLabel(item.at)}</time>
                </p>
              ) : item.type === "message" ? (
                <Bubble message={item.message} name={nameOf(item.message.author, people, me)} mine={isMe(item.message.author, me)} first={item.first} last={item.last} />
              ) : null}
            </div>
          ))}
          {newer && (
            <div className="record-newer">
              <Button size="sm" variant="ghost" busy={thread.isFetchingPreviousPage} onClick={() => void thread.fetchPreviousPage()}>
                {t("communication.showNewer")}
              </Button>
              <Link to={`/communication/${channelId}`} className="btn btn-sm">
                {t("chat.jumpLatest")}
              </Link>
            </div>
          )}
        </div>
      </div>
      <div className="conversation-foot">
        <Foot conversation={c} companies={companies} people={people} onSent={() => (at ? void navigate(`/communication/${channelId}`) : scroll.toEnd())} />
      </div>
    </div>
  );
}

function Head({ conversation: c, companies, people, me, onEdit }: { conversation: RecordConversation; companies: readonly RecordCompany[]; people: People; me: Me; onEdit: () => void }) {
  const t = useT();
  const archive = useArchiveChannel(c.channel_id);
  const company = companies.find((x) => x.id === c.company_id)?.name ?? "";
  const names = c.members.map((m) => nameOf(m, people, me)).join(", ");
  const who = c.kind === "announcements" ? t("communication.everyoneAt", { company }) : c.kind === "direct" ? company : names;
  const about = [c.topic, who].filter(Boolean).join(" · ");
  return (
    <header className="record-head">
      <Link to="/communication" className="icon-btn chat-back" aria-label={t("communication.back")} title={t("communication.back")}>
        <ArrowLeft size={15} aria-hidden />
      </Link>
      <RecordMark conversation={c} people={people} />
      <div className="record-head-text">
        <h1 className="truncate">{titleOf(c, people)}</h1>
        <p className="truncate" title={about}>
          {about}
        </p>
      </div>
      {c.can_edit && !c.archived && (
        <>
          <IconButton icon={Pencil} label={t("communication.editChannel")} onClick={onEdit} />
          <IconButton icon={Archive} label={t("communication.archiveChannel")} disabled={archive.isPending} onClick={() => archive.mutate(true)} />
        </>
      )}
      {c.can_edit && c.archived && (
        <Button size="sm" icon={ArchiveRestore} busy={archive.isPending} onClick={() => archive.mutate(false)}>
          {t("communication.reopenChannel")}
        </Button>
      )}
      {c.task_id && (
        <Link to={`/tasks/${c.task_id}`} className="btn btn-sm">
          {t("chat.openTask")}
        </Link>
      )}
    </header>
  );
}

function Foot({ conversation: c, companies, people, onSent }: { conversation: RecordConversation; companies: readonly RecordCompany[]; people: People; onSent: () => void }) {
  const t = useT();
  const box = useRef<HTMLTextAreaElement>(null);
  const draftKey = `channel:${c.channel_id}`;
  const [draft, setDraft] = useDraft(draftKey);
  const post = usePost(c.channel_id);
  const stop = useEmergencyStop();
  if (c.chat_with) {
    return (
      <p className="record-foot-note">
        <Link to={`/chat/${c.chat_with}`} className="btn btn-primary">
          <span>{t("communication.openInChat")}</span>
          <ArrowRight size={14} aria-hidden />
        </Link>
      </p>
    );
  }
  if (!c.can_write) return <p className="chat-closed">{t(c.archived ? "communication.archivedNote" : c.kind === "task" ? "communication.readOnlyTask" : "communication.readOnly")}</p>;
  const missed = unreached(c, companies);
  const alone = c.kind === "channel" && employeesIn(c).every((id) => people.get(id)?.retired ?? true);
  return (
    <>
      <ChatComposer
        boxRef={box}
        name={c.name}
        placeholder={c.kind === "announcements" ? t("communication.writeAnnouncement") : undefined}
        draft={draft}
        onDraft={setDraft}
        onSend={(text) =>
          post
            .mutateAsync(text)
            .then(onSent)
            .catch((e: unknown) => {
              // The words go back into the box, before anything typed since, also when another conversation is open by now.
              drafts.set((all) => withDraft(all, draftKey, [text, all[draftKey]].filter(Boolean).join("\n\n")));
              toast("error", t("communication.notSent"), failText(e));
            })
        }
        sendLabel={t("chat.send")}
        closed={null}
        note={stop.data?.engaged ? t("communication.stopEngaged") : alone ? t("communication.nobodyInChannel") : null}
        onStop={null}
        stopping={false}
      />
      <p className="record-foot-hint">
        {t("communication.readLater")}
        {missed.length > 0 && ` ${t("communication.notReached", { names: missed.map((p) => p.name).join(", ") })}`}
      </p>
      <RulesLinks companyId={c.company_id} people={missed.filter((p) => p.could_read)} />
    </>
  );
}

function Bubble({ message: m, name, mine, first, last }: { message: ChatMessage; name: string; mine: boolean; first: boolean; last: boolean }) {
  const t = useT();
  if (m.author.type === "system")
    return (
      <div className="chat-notice selectable" role="note">
        {m.body}
      </div>
    );
  const body = shownBody(m.body, m.author.type !== "employee");
  const time = formatClock(m.created_at);
  return (
    <article className={cx("bubble-row", mine ? "is-mine" : "is-theirs", first && "is-first", last && "is-last")} aria-label={mine ? t("chat.fromYouAt", { time }) : t("chat.fromAt", { name, time })}>
      <div className="bubble">
        {!mine && first && <p className="record-author">{name}</p>}
        {!mine && !UNNAMED.has(m.kind) && <p className="bubble-kind">{t(`chat.kind.${m.kind}`)}</p>}
        {/* An employee's words are untrusted: the safe renderer ignores HTML, opens no link and loads no image. */}
        <div className="selectable">{mine ? <p className="bubble-plain">{body}</p> : <RichReply text={body} />}</div>
        {m.attachments.length > 0 && (
          <ul className="bubble-files" aria-label={t("chat.attachments")}>
            {m.attachments.map((a, i) => (
              <li key={i}>
                <button type="button" title={t("chat.copyPath", { path: a.location })} onClick={() => void copyText(a.location, t("chat.pathCopied"))}>
                  {a.kind === "link" ? <Link2 size={14} aria-hidden /> : <FileText size={14} aria-hidden />}
                  <span className="truncate">{a.name}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="bubble-meta">
          {m.edited_at && <span>{t("chat.edited")}</span>}
          <SentAt at={m.created_at} clock />
        </p>
      </div>
      <div className="bubble-side">
        <IconButton icon={Copy} size={13} label={t("chat.copyMessage")} onClick={() => void copyText(body, t("chat.messageCopied"))} />
      </div>
    </article>
  );
}
