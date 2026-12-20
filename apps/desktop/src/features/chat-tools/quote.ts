/** Quoting a passage: the text logic. No JSX, no DOM; unit tested in `quote.test.ts`. */
import type { ChatMessage } from "@/lib/api-chat";

/** Same limit as aai-app `QUOTE_MAX_CHARS`, counted in characters, not UTF-16 units. */
export const QUOTE_MAX_CHARS = 2000;

/** The text as it will be quoted: trimmed, and cut with "…" when too long. Empty when there is nothing to quote. */
export function quoteText(raw: string): string {
  const text = raw.replace(/\r\n?/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
  const chars = Array.from(text);
  return chars.length <= QUOTE_MAX_CHARS ? text : `${chars.slice(0, QUOTE_MAX_CHARS - 1).join("").trimEnd()}…`;
}

export interface QuotedBody {
  quote: string | null;
  text: string;
}

/**
 * A stored message split into the passage it quotes and the words of its author. Only a message
 * that references another one is split: somebody may also simply type a line starting with ">".
 */
export function splitQuote(message: Pick<ChatMessage, "body" | "references">): QuotedBody {
  const lines = message.body.split("\n");
  const end = lines.findIndex((l) => !l.startsWith(">"));
  if (message.references.messages.length === 0 || end < 1 || lines[end] !== "") return { quote: null, text: message.body };
  return {
    quote: lines
      .slice(0, end)
      .map((l) => l.replace(/^> ?/, ""))
      .join("\n"),
    text: lines.slice(end + 1).join("\n"),
  };
}
