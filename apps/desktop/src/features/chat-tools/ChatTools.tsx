/** Buttons for a message and for a conversation. Each works on its own; mount them where they fit. */
import { MailOpen, Pin, PinOff, Quote } from "lucide-react";
import { IconButton } from "@/components/ui";
import type { ChatMessage } from "@/lib/api-chat";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { useT } from "@/lib/i18n";
import { useChatPins, useMarkUnread, useSetPinned } from "./data";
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

/** Keeps a conversation at the top of the list, for this person only. */
export function PinButton({ employeeId, name }: { employeeId: string; name: string }) {
  const t = useT();
  const pins = useChatPins();
  const set = useSetPinned(employeeId);
  if (!pins.data) return null;
  const pinned = pins.data.includes(employeeId);
  return (
    <IconButton icon={pinned ? PinOff : Pin} label={t(pinned ? "chatTools.unpin" : "chatTools.pin", { name })} active={pinned} disabled={set.isPending} onClick={() => set.mutate(!pinned)} />
  );
}

/** Marks the newest message of the employee unread. Leave it out when they never wrote or it is unread already. */
export function MarkUnreadButton({ employeeId, onMarked }: { employeeId: string; onMarked?: () => void }) {
  const t = useT();
  const unread = useMarkUnread(employeeId, onMarked);
  return <IconButton icon={MailOpen} label={t("chatTools.markUnread")} disabled={unread.isPending} onClick={() => unread.mutate(null)} />;
}
