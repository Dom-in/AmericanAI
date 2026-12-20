/** Messages waiting above the message box until the employee is free. Nothing here has been sent. */
import { Clock3, Pencil, SendHorizontal, X } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { IconButton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { followUps, removeFollowUp, sendFollowUp } from "./queue";
import { useStored } from "./stored";

/** `onEdit` takes the text, and the passage it answers, back into the message box. */
export function FollowUps({ employeeId, name, onEdit }: { employeeId: string; name: string; onEdit: (text: string, quote: ChatQuote | null) => void }) {
  const t = useT();
  const client = useQueryClient();
  const [all] = useStored(followUps);
  const [sending, setSending] = useState<string | null>(null);
  const mine = all.filter((f) => f.employeeId === employeeId);
  if (mine.length === 0) return null;
  return (
    <section className="follow-ups" aria-label={t("chat.followUps")}>
      <p className="follow-ups-head">
        <Clock3 size={13} aria-hidden />
        {t(mine.some((f) => f.held) ? "chat.followUpsHeld" : "chat.followUpsWhen", { name })}
      </p>
      <ul>
        {mine.map((f) => (
          <li key={f.id}>
            <span className="follow-up-text">
              <span className="truncate selectable" title={f.text}>
                {f.text}
              </span>
              {f.quote && (
                <span className="follow-up-quote truncate">
                  {t("chatTools.quoted")} {f.quote.text}
                </span>
              )}
              {f.error && (
                <span className="tone-danger truncate" role="alert">
                  {t("chat.notSent")} {f.error}
                </span>
              )}
            </span>
            <IconButton
              icon={SendHorizontal}
              size={14}
              label={t("chat.sendNow")}
              disabled={sending === f.id}
              onClick={() => {
                setSending(f.id);
                void sendFollowUp(client, f).finally(() => setSending(null));
              }}
            />
            <IconButton
              icon={Pencil}
              size={14}
              label={t("chat.editFollowUp")}
              disabled={sending === f.id}
              onClick={() => {
                removeFollowUp(f.id);
                onEdit(f.text, f.quote ?? null);
              }}
            />
            <IconButton icon={X} size={14} label={t("chat.removeFollowUp")} disabled={sending === f.id} onClick={() => removeFollowUp(f.id)} />
          </li>
        ))}
      </ul>
    </section>
  );
}
