/** One message. The owner's are accent pills on the right; everyone else's quiet cards on the left. */
import { AlertTriangle, Copy, FileText, Link2, RotateCcw } from "lucide-react";
import { memo, type ReactNode } from "react";
import { Button, IconButton, cx } from "@/components/ui";
import { Markdown } from "@/features/workspace/Markdown";
import type { ChatMessage, ChatMessageKind } from "@/lib/api-chat";
import { copyText } from "@/lib/clipboard";
import { formatClock, formatDateTime } from "@/lib/format";
import { useT } from "@/lib/i18n";
import type { Outgoing } from "./data";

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
  children?: ReactNode;
}

export const MessageBubble = memo(function MessageBubble({ message: m, name, first, last, children }: Props) {
  const t = useT();
  const time = formatClock(m.created_at);
  if (m.author.type === "system") {
    return (
      <div className="chat-notice selectable" role="note">
        {m.body}
      </div>
    );
  }
  const mine = m.author.type === "owner";
  return (
    <article className={cx("bubble-row", mine ? "is-mine" : "is-theirs", first && "is-first", last && "is-last")} aria-label={t(mine ? "chat.fromYouAt" : "chat.fromAt", { name, time })}>
      <div className={cx("bubble", !mine && NEEDS_OWNER.has(m.kind) && "needs-owner")}>
        {!mine && NAMED.has(m.kind) && <p className="bubble-kind">{t(`chat.kind.${m.kind}`)}</p>}
        {/* An employee's words are untrusted: the safe renderer ignores HTML, opens no link and loads no image. */}
        {mine ? <p className="bubble-plain selectable">{m.body}</p> : <Markdown text={m.body} />}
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
        {children}
      </div>
      <div className="bubble-side">
        <time className="num" dateTime={m.created_at} title={formatDateTime(m.created_at)}>
          {time}
        </time>
        {m.edited_at && <span>{t("chat.edited")}</span>}
        <IconButton icon={Copy} size={13} label={t("chat.copyMessage")} onClick={() => void copyText(m.body, t("chat.messageCopied"))} />
      </div>
    </article>
  );
});

/** A message on its way, or one that did not go out. */
export function OutgoingBubble({ message: m, onRetry, onPutBack }: { message: Outgoing; onRetry: () => void; onPutBack: () => void }) {
  const t = useT();
  return (
    <article className={cx("bubble-row is-mine is-first is-last", !m.error && "is-sending")} aria-label={t("chat.yourMessage")}>
      <div className="bubble">
        <p className="bubble-plain selectable">{m.text}</p>
      </div>
      {m.error ? (
        <div className="bubble-failed" role="alert">
          <AlertTriangle size={14} aria-hidden />
          <span>
            {t("chat.notSent")} <span className="muted selectable">{m.error.message}</span>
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
