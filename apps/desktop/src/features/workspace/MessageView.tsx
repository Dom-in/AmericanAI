import { AlertTriangle, ArrowRightLeft, Copy, RotateCcw } from "lucide-react";
import { memo } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorReference, IconButton } from "@/components/ui";
import { MessageFiles } from "@/features/attachments/MessageFiles";
import type { ConversationMessage, ReplyMeta } from "@/lib/api";
import type { Attachment } from "@/lib/api-attachments";
import { copyText } from "@/lib/clipboard";
import { FAILURE_CLASS_LABEL, errorReference, failureCopy, isRetryable } from "@/lib/failures";
import { PRICING_SOURCE_LABEL, formatClock, formatDateTime, formatInt, formatLatency, formatUsd } from "@/lib/format";
import { t, useT } from "@/lib/i18n";
import { RichReply } from "@/features/chat/rich/RichReply";
import { rich } from "@/components/RichText";
import { RawDetail } from "@/components/BackendReason";
import { SentRecording } from "@/features/voice/VoicePlayer";
import { SpeakButton } from "@/features/voice/SpeakButton";
import { shownBody } from "@/features/chat/people";

const NO_FILES: readonly Attachment[] = [];

export function messageText(message: ConversationMessage): string {
  return message.content.map((p) => (p.type === "text" ? p.text : "")).join("");
}

/** The facts line under a reply. Everything on it was measured or reported; unknowns say so. */
export function replyFacts(reply: ReplyMeta): string[] {
  const facts: string[] = [];
  if (reply.cancelled) {
    facts.push(t("workspace.fact.stoppedNoUsage"));
  } else {
    facts.push(
      reply.input_tokens == null && reply.output_tokens == null
        ? t("workspace.fact.tokensNotReported")
        : t("workspace.fact.tokens", { input: reply.input_tokens == null ? "?" : formatInt(reply.input_tokens), output: reply.output_tokens == null ? "?" : formatInt(reply.output_tokens) }),
    );
    if (reply.cost_usd != null) facts.push(`${formatUsd(reply.cost_usd)}${reply.pricing_source ? ` (${PRICING_SOURCE_LABEL[reply.pricing_source]})` : ""}`);
    else facts.push(t(reply.pricing_source ? "workspace.fact.costUnknownTokens" : "workspace.fact.costUnknownPricing"));
  }
  facts.push(formatLatency(reply.latency_ms));
  if (reply.stop_reason === "max_tokens") facts.push(t("workspace.fact.cutOff"));
  if (reply.stop_reason === "content_filter") facts.push(t("workspace.fact.contentFilter"));
  return facts;
}

interface Props {
  message: ConversationMessage;
  /** Files sent with it. */
  files?: readonly Attachment[];
  /** The model answering changed since the previous reply. */
  switchedFrom: ReplyMeta | null;
  /** Offer to generate this reply again (only on the last message, when idle). */
  onRegenerate?: () => void;
}

/**
 * One message of a thread. Memoised: while a reply streams the workspace renders
 * every frame, and messages already in the thread (stable objects from the query
 * cache) are not rendered again.
 */
export const MessageView = memo(function MessageView({ message, files = NO_FILES, switchedFrom, onRegenerate }: Props) {
  const t = useT();
  // The practice mode's fixed line is shown in the owner's language, as in the team chat.
  const text = message.role === "user" ? messageText(message) : shownBody(messageText(message), false);

  if (message.role === "user") {
    return (
      <article className="msg msg-user" aria-label={t("workspace.you")}>
        <header className="msg-head">
          <span className="msg-author">{t("workspace.you")}</span>
          <time className="faint" dateTime={message.created_at} title={formatDateTime(message.created_at)}>
            {formatClock(message.created_at)}
          </time>
        </header>
        <MessageFiles files={files.filter((f) => f.kind !== "voice")} />
        {files.map((f) => f.kind === "voice" && <SentRecording key={f.id} recording={f} />)}
        {text && <div className="msg-body msg-plain selectable">{text}</div>}
      </article>
    );
  }

  const reply = message.reply;
  const isMock = reply?.provider === "mock";
  return (
    <>
      {switchedFrom && reply && (
        <div className="msg-switch" role="note">
          <ArrowRightLeft size={12} aria-hidden />
          <span>
            {rich(t("workspace.continuedOn", { account: reply.account_name }), { model: <strong>{reply.model_id}</strong> })}
            <span className="faint"> {t("workspace.wasOn", { model: switchedFrom.model_id, account: switchedFrom.account_name })}</span>
          </span>
        </div>
      )}
      <article className="msg msg-assistant" aria-label={reply ? t("workspace.replyFrom", { model: reply.model_id }) : t("workspace.reply")}>
        <header className="msg-head">
          <span className="msg-author">{reply?.model_id ?? t("workspace.assistant")}</span>
          {reply && <span className="faint">{reply.account_name}</span>}
          {reply?.fallback_from && (
            <span className="faint" title={t("workspace.fellBackTitle")}>
              {t("workspace.fellBackFrom", { model: reply.fallback_from })}
            </span>
          )}
          {isMock && (
            <Badge tone="warn" title={t("workspace.mockTitle")}>
              {t("workspace.mockOutput")}
            </Badge>
          )}
          {reply?.cancelled && <Badge>{t("workspace.stopped")}</Badge>}
          <time className="faint" dateTime={message.created_at} title={formatDateTime(message.created_at)}>
            {formatClock(message.created_at)}
          </time>
          <span className="msg-tools">
            {text && <IconButton icon={Copy} label={t("workspace.copyReply")} size={13} onClick={() => void copyText(text, t("workspace.replyCopied"))} />}
            {text && <SpeakButton id={message.id} text={text} />}
            {onRegenerate && !message.error && <IconButton icon={RotateCcw} label={t("workspace.regenerate")} size={13} onClick={onRegenerate} />}
          </span>
        </header>

        {text && (
          <div className="msg-body">
            <RichReply text={text} />
          </div>
        )}
        {!text && reply?.cancelled && <p className="msg-body muted">{t("workspace.stoppedBeforeText")}</p>}

        {message.error ? (
          <FailureBlock message={message} onRetry={onRegenerate} />
        ) : (
          reply && (
            <footer className="msg-facts num">
              {replyFacts(reply).map((fact, i) => (
                <span key={i}>{fact}</span>
              ))}
            </footer>
          )
        )}
      </article>
    </>
  );
});

function FailureBlock({ message, onRetry }: { message: ConversationMessage; onRetry?: () => void }) {
  const t = useT();
  const error = message.error;
  if (!error) return null;
  const copy = failureCopy(error.kind, error.message);
  const accountProblem = error.class === "account_unavailable";
  return (
    <div className="msg-failure" role="alert">
      <AlertTriangle size={15} aria-hidden />
      <div className="msg-failure-body">
        <div className="msg-failure-title">
          <strong>{copy.title}</strong>
          <Badge tone="danger">{FAILURE_CLASS_LABEL[error.class] ?? error.class}</Badge>
          {error.retry_after_secs != null && <span className="muted">{t("workspace.waitSecs", { seconds: error.retry_after_secs })}</span>}
        </div>
        <p>{copy.advice}</p>
        <p className="msg-failure-raw">
          <RawDetail detail={error.message} />
        </p>
        <ErrorReference reference={errorReference("provider", error.kind)} message={error.message} />
        <div className="msg-failure-actions">
          {onRetry && (
            <Button size="sm" icon={RotateCcw} onClick={onRetry}>
              {isRetryable(error.class) ? t("common.retry") : t("workspace.retryWithSelected")}
            </Button>
          )}
          {accountProblem && (
            <Link to="/connections" className="link-btn">
              {t("workspace.openArea", { area: t("nav.area.connections.label") })}
            </Link>
          )}
          {message.reply && (
            <span className="faint">
              {t("workspace.failedAfter", { model: message.reply.model_id, account: message.reply.account_name, time: formatLatency(message.reply.latency_ms) })}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
