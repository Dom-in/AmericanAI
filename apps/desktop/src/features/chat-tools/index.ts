/**
 * Small chat tools: quote, pin, archive, mark unread. How the chat screen uses them:
 *
 * - Quote: `const [quote, setQuote] = useQuote(employeeId)`. Put `data-message-id={m.id}` on the
 *   element that holds a message's text and `<QuoteSelection container={scroller} onQuote={setQuote} />`
 *   beside the list; `<QuoteDraft>` goes above the message box. Send with
 *   `postMessage(employeeId, text, quote)` (chat/data.ts), then `setQuote(null)`.
 *   `<QuotedText message={m} />` shows the owner's messages; an employee's go through Markdown.
 * - Mark unread: while `heldUnread.get(employeeId)` is set, do not mark the conversation read;
 *   call `heldUnread.set(employeeId, null)` when the owner leaves it.
 * - Pins: `splitPinned(rows, useChatPins().data ?? [])` for the list.
 */
export { MessageTools } from "./ChatTools";
export { QuoteDraft, QuotedText } from "./QuoteParts";
export { QuoteSelection } from "./QuoteSelection";
export { useChatPins, useMarkUnread, useQuote, useSetArchived, useSetPinned } from "./data";
export { heldUnread, keyed, quotes } from "./keyed";
export { splitPinned } from "./pins";
export { quoteText, splitQuote } from "./quote";
