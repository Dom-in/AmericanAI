/** One message. The owner's are accent pills on the right; everyone else's quiet cards on the left. */
import { AlertTriangle, Check, Copy, FileText, GraduationCap, Info, Link2, RotateCcw } from "lucide-react";
import { memo, useId, useState } from "react";
import { Link } from "react-router";
import { Button, IconButton, cx } from "@/components/ui";
import { SourceList } from "@/features/knowledge/SourceList";
import { AnswerFacts, NotCounted } from "./Answers";
import type { ChatMessage, ChatMessageKind, ChatReply } from "@/lib/api-chat";
import { MessageTools, QuotedText } from "@/features/chat-tools";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { copyText } from "@/lib/clipboard";
import { formatClock } from "@/lib/format";
import { useT } from "@/lib/i18n";
import type { Outgoing } from "./data";
import { shownBody } from "./people";
import { RichReply } from "./rich/RichReply";
import { taskOf, type QuestionState } from "./work";
import type { Attachment } from "@/lib/api-attachments";
import { SentRecording } from "@/features/voice/VoicePlayer";
import { SpeakButton } from "@/features/voice/SpeakButton";
import { BackendReason } from "@/components/BackendReason";
import { failText } from "@/components/LoadProblem";
import { RefusalStep } from "@/components/Refusal";
import { SentAt } from "@/components/SentAt";

/** Kinds worth naming above the text; plain chat and the owner's own words are not. */
const NAMED: ReadonlySet<ChatMessageKind> = new Set<ChatMessageKind>([
  "task_assignment",
  "progress_update",
  "research_finding",
  "implementation_note",
  "question",
  "blocker",
  "review_request",
  "review_result",
  "approval_request",
  "approval_decision",
  "completion_report",
  "escalation",
  "handover_notice",
  "announcement",
]);
const NEEDS_OWNER: ReadonlySet<ChatMessageKind> = new Set<ChatMessageKind>(["question", "blocker", "approval_request", "escalation", "review_request"]);

interface Props {
  message: ChatMessage;
  /** Who writes here, for messages that are neither the owner's nor the app's. */
  name: string;
  first: boolean;
  last: boolean;
  /** Set on a question put to the owner. */
  question: QuestionState | null;
  onAnswer: () => void;
  employeeId: string;
  /** Null when nothing can be written here any more. */
  onQuote: ((quote: ChatQuote) => void) | null;
  /** Goes to a quoted message. */
  onOpenQuoted: (messageId: string) => void;
  /** The work this message is the answer of, when known. */
  reply: ChatReply | null;
  /** The recording of a voice message; its words are the text. */
  recording: Attachment | null;
  companyId: string;
  /** Set on the owner's own message when it can become a lesson. */
  onRemember: ((message: ChatMessage) => void) | null;
}

export const MessageBubble = memo(function MessageBubble({ message: m, name, first, last, question, onAnswer, employeeId, onQuote, onOpenQuoted, reply, recording, companyId, onRemember }: Props) {
  const t = useT();
  const time = formatClock(m.created_at);
  const [facts, setFacts] = useState(false);
  const factsId = useId();
  if (m.author.type === "system") {
    return (
      <div className="chat-notice selectable" role="note">
        {m.body}
      </div>
    );
  }
  const mine = m.author.type === "owner";
  const task = mine || m.kind === "chat" ? null : taskOf(m);
  const asks = !mine && NEEDS_OWNER.has(m.kind) && !question?.answered;
  return (
    <article className={cx("bubble-row", mine ? "is-mine" : "is-theirs", first && "is-first", last && "is-last")} aria-label={t(mine ? "chat.fromYouAt" : "chat.fromAt", { name, time })}>
      <div className={cx("bubble", asks && "needs-owner")}>
        {!mine && NAMED.has(m.kind) && <p className="bubble-kind">{t(`chat.kind.${m.kind}`)}</p>}
        {/* An employee's words are untrusted: the safe renderer ignores HTML, opens no link and loads no image. */}
        {recording && <SentRecording recording={recording} />}
        <div className="selectable" data-message-id={m.id}>
          {mine ? <QuotedText message={m} onOpen={onOpenQuoted} /> : <RichReply text={shownBody(m.body, mine)} />}
        </div>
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
        {reply?.state === "stopped" && (
          <p className="bubble-incomplete">
            {t("chat.answerIncomplete")} {reply.reason && <BackendReason className="selectable" text={reply.reason} />}
          </p>
        )}
        {reply && <SourceList sources={reply.sources} text={m.body} name={name} companyId={companyId} />}
        {reply?.usage && !reply.usage.counted_in_limits && <NotCounted />}
        {(question || task) && (
          <div className="ask-foot">
            {question?.answered && (
              <span className="muted">
                <Check size={13} aria-hidden /> {t("chat.answered")}
              </span>
            )}
            {question && !question.answered && (
              <Button size="sm" variant="primary" onClick={onAnswer}>
                {t("chat.answer")}
              </Button>
            )}
            {task && <Link to={`/tasks/${task}`}>{t("chat.openTask")}</Link>}
            {question?.blocking && !question.answered && <span className="muted">{t("chat.cannotGoOn", { name })}</span>}
          </div>
        )}
        {/* The day is on the separator above, so only the clock; the full date on hover. */}
        <p className="bubble-meta">
          {m.edited_at && <span>{t("chat.edited")}</span>}
          <SentAt at={m.created_at} clock />
        </p>
      </div>
      <div className="bubble-side">
        <IconButton icon={Copy} size={13} label={t("chat.copyMessage")} onClick={() => void copyText(shownBody(m.body, mine), t("chat.messageCopied"))} />
        {!mine && <SpeakButton id={m.id} text={shownBody(m.body, mine)} />}
        {onQuote && <MessageTools message={m} employeeId={employeeId} onQuote={onQuote} />}
        {onRemember && <IconButton icon={GraduationCap} size={13} label={t("learned.chat.ask")} onClick={() => onRemember(m)} />}
        {reply?.usage && <IconButton icon={Info} size={13} label={t("chat.answerDetails")} aria-expanded={facts} aria-controls={facts ? factsId : undefined} onClick={() => setFacts((f) => !f)} />}
      </div>
      {facts && reply?.usage && <AnswerFacts id={factsId} usage={reply.usage} />}
    </article>
  );
}, sameBubble);

/** Messages already shown are not rendered again while the rest of the page updates. */
function sameBubble(a: Props, b: Props): boolean {
  return a.message === b.message && a.name === b.name && a.first === b.first && a.last === b.last && a.onAnswer === b.onAnswer && a.employeeId === b.employeeId && a.onQuote === b.onQuote && a.onOpenQuoted === b.onOpenQuoted && a.reply === b.reply && a.recording === b.recording && a.onRemember === b.onRemember && a.question?.answered === b.question?.answered && a.question?.blocking === b.question?.blocking;
}

/** A message on its way, or one that did not go out. */
export function OutgoingBubble({ message: m, onRetry, onPutBack }: { message: Outgoing; onRetry: () => void; onPutBack: () => void }) {
  const t = useT();
  return (
    <article className={cx("bubble-row is-mine is-first is-last", !m.error && "is-sending")} aria-label={t("chat.yourMessage")}>
      <div className="bubble">
        {m.quote && <blockquote className="quote-passage quote-clamp">{m.quote.text}</blockquote>}
        <p className="bubble-plain selectable">{m.text}</p>
      </div>
      {m.error ? (
        <div className="bubble-failed" role="alert">
          <AlertTriangle size={14} aria-hidden />
          <span>
            {t("chat.notSent")} <span className="muted selectable">{failText(m.error)}</span> <RefusalStep error={m.error} />
          </span>
          <Button size="sm" icon={RotateCcw} onClick={onRetry}>
            {t("chat.sendAgain")}
          </Button>
          <Button size="sm" variant="ghost" onClick={onPutBack}>
            {t("chat.putBack")}
          </Button>
        </div>
      ) : (
        <div className="bubble-side is-shown">{t("chat.sending")}</div>
      )}
    </article>
  );
}
