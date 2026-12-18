import { AlertTriangle, ArrowRightLeft, Copy, RotateCcw } from "lucide-react";
import { memo } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorReference, IconButton } from "@/components/ui";
import type { ConversationMessage, ReplyMeta } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { FAILURE_CLASS_LABEL, errorReference, failureCopy, isRetryable } from "@/lib/failures";
import { PRICING_SOURCE_LABEL, formatClock, formatDateTime, formatInt, formatLatency, formatUsd } from "@/lib/format";
import { Markdown } from "./Markdown";

export function messageText(message: ConversationMessage): string {
  return message.content.map((p) => (p.type === "text" ? p.text : "")).join("");
}

/** The facts line under a reply. Everything on it was measured or reported; unknowns say so. */
export function replyFacts(reply: ReplyMeta): string[] {
  const facts: string[] = [];
  if (reply.cancelled) {
    facts.push("usage not reported for a stopped reply");
  } else {
    facts.push(reply.input_tokens == null && reply.output_tokens == null ? "tokens not reported" : `${reply.input_tokens == null ? "?" : formatInt(reply.input_tokens)} in / ${reply.output_tokens == null ? "?" : formatInt(reply.output_tokens)} out tokens`);
    if (reply.cost_usd != null) facts.push(`${formatUsd(reply.cost_usd)}${reply.pricing_source ? ` (${PRICING_SOURCE_LABEL[reply.pricing_source]})` : ""}`);
    else facts.push(reply.pricing_source ? "cost unknown (tokens not reported)" : "cost unknown (no pricing for this model)");
  }
  facts.push(formatLatency(reply.latency_ms));
  if (reply.stop_reason === "max_tokens") facts.push("cut off at the output limit");
  if (reply.stop_reason === "content_filter") facts.push("stopped by the provider's content filter");
  return facts;
}

interface Props {
  message: ConversationMessage;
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
export const MessageView = memo(function MessageView({ message, switchedFrom, onRegenerate }: Props) {
  const text = messageText(message);

  if (message.role === "user") {
    return (
      <article className="msg msg-user" aria-label="You">
        <header className="msg-head">
          <span className="msg-author">You</span>
          <time className="faint" dateTime={message.created_at} title={formatDateTime(message.created_at)}>
            {formatClock(message.created_at)}
          </time>
        </header>
        <div className="msg-body msg-plain selectable">{text}</div>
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
            Continued on <strong>{reply.model_id}</strong> via {reply.account_name}
            <span className="faint"> (was {switchedFrom.model_id} via {switchedFrom.account_name})</span>
          </span>
        </div>
      )}
      <article className="msg msg-assistant" aria-label={reply ? `Reply from ${reply.model_id}` : "Reply"}>
        <header className="msg-head">
          <span className="msg-author">{reply?.model_id ?? "Assistant"}</span>
          {reply && <span className="faint">{reply.account_name}</span>}
          {reply?.fallback_from && (
            <span className="faint" title="The account or model you chose could not answer, so the router used the next one that could.">
              fell back from {reply.fallback_from}
            </span>
          )}
          {isMock && (
            <Badge tone="warn" title="Produced by the built-in mock provider: a scripted echo, not AI output">
              Mock output
            </Badge>
          )}
          {reply?.cancelled && <Badge>Stopped</Badge>}
          <time className="faint" dateTime={message.created_at} title={formatDateTime(message.created_at)}>
            {formatClock(message.created_at)}
          </time>
          <span className="msg-tools">
            {text && <IconButton icon={Copy} label="Copy reply" size={13} onClick={() => void copyText(text, "Reply copied")} />}
            {onRegenerate && !message.error && <IconButton icon={RotateCcw} label="Regenerate with the selected model" size={13} onClick={onRegenerate} />}
          </span>
        </header>

        {text && (
          <div className="msg-body">
            <Markdown text={text} />
          </div>
        )}
        {!text && reply?.cancelled && <p className="msg-body muted">Stopped before any text arrived.</p>}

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
  const error = message.error;
  if (!error) return null;
  const copy = failureCopy(error.kind);
  const accountProblem = error.class === "account_unavailable";
  return (
    <div className="msg-failure" role="alert">
      <AlertTriangle size={15} aria-hidden />
      <div className="msg-failure-body">
        <div className="msg-failure-title">
          <strong>{copy.title}</strong>
          <Badge tone="danger">{FAILURE_CLASS_LABEL[error.class] ?? error.class}</Badge>
          {error.retry_after_secs != null && <span className="muted">provider asks to wait {error.retry_after_secs} s</span>}
        </div>
        <p>{copy.advice}</p>
        <p className="msg-failure-raw selectable">{error.message}</p>
        <ErrorReference reference={errorReference("provider", error.kind)} message={error.message} />
        <div className="msg-failure-actions">
          {onRetry && (
            <Button size="sm" icon={RotateCcw} onClick={onRetry}>
              {isRetryable(error.class) ? "Retry" : "Retry with the selected model"}
            </Button>
          )}
          {accountProblem && (
            <Link to="/accounts" className="link-btn">
              Open AI Accounts
            </Link>
          )}
          {message.reply && (
            <span className="faint">
              {message.reply.model_id} via {message.reply.account_name} · failed after {formatLatency(message.reply.latency_ms)}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
