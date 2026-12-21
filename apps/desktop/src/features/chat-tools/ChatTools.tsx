/** The tools beside a message. Pin and "Mark as unread" for a whole conversation are in the menu of its row (chat/PeopleColumn.tsx). */
import { MailOpen, Quote } from "lucide-react";
import { IconButton } from "@/components/ui";
import type { ChatMessage } from "@/lib/api-chat";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { useT } from "@/lib/i18n";
import { useMarkUnread } from "./data";
import { quoteText, splitQuote } from "./quote";

/** Next to a message's "Copy": quote all of it, or mark the conversation unread from here on. */
export function MessageTools({ message: m, employeeId, onQuote, onMarkedUnread }: { message: ChatMessage; employeeId: string; onQuote: (quote: ChatQuote) => void; onMarkedUnread?: () => void }) {
  const t = useT();
  const unread = useMarkUnread(employeeId, onMarkedUnread);
  const text = quoteText(splitQuote(m).text);
  return (
    <>
      {text && <IconButton icon={Quote} size={13} label={t("chatTools.quoteMessage")} onClick={() => onQuote({ message_id: m.id, text })} />}
      {m.author.type === "employee" && <IconButton icon={MailOpen} size={13} label={t("chatTools.unreadFromHere")} disabled={unread.isPending} onClick={() => unread.mutate(m.id)} />}
    </>
  );
}
