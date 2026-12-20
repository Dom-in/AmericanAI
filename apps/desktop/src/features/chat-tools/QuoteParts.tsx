/** The quoted passage: above the message box while answering, and in a message that was sent. */
import { X } from "lucide-react";
import { IconButton } from "@/components/ui";
import type { ChatMessage, MessageId } from "@/lib/api-chat";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { useT } from "@/lib/i18n";
import { splitQuote } from "./quote";
import "./chat-tools.css";

/** Sits directly above the message box. `author` is who wrote the passage, as shown in the chat. */
export function QuoteDraft({ quote, author, onRemove }: { quote: ChatQuote; author: string; onRemove: () => void }) {
  const t = useT();
  return (
    <div className="quote-draft">
      <div className="quote-draft-text">
        <p className="quote-author">{t("chatTools.replyingTo", { name: author })}</p>
        <blockquote className="quote-passage quote-clamp">{quote.text}</blockquote>
      </div>
      <IconButton icon={X} label={t("chatTools.removeQuote")} onClick={onRemove} />
    </div>
  );
}

/**
 * The owner's own message as plain text, with the passage it answers set apart. With `onOpen`
 * the passage is a button that leads to the message it comes from.
 */
export function QuotedText({ message, onOpen }: { message: ChatMessage; onOpen?: (source: MessageId) => void }) {
  const t = useT();
  const { quote, text } = splitQuote(message);
  const source = message.references.messages[0];
  return (
    <>
      {quote !== null &&
        (onOpen && source ? (
          <button type="button" className="quote-open" title={t("chatTools.openQuoted")} onClick={() => onOpen(source)}>
            <span className="sr-only">{t("chatTools.quoted")}</span>
            <span className="quote-passage quote-clamp">{quote}</span>
          </button>
        ) : (
          <blockquote className="quote-passage selectable">{quote}</blockquote>
        ))}
      <p className="bubble-plain selectable">{text}</p>
    </>
  );
}
