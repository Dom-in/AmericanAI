/**
 * Under the owner's own message while nobody has read it: what happens to it next, in plain
 * words, and Edit and Remove. The backend refuses both once the message has been read.
 */
import { Clock3, Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui";
import { failText } from "@/components/LoadProblem";
import { chatApi, type ChatQueued } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { Cause } from "./Answers";

export function QueuedLine({ employeeId, name, item }: { employeeId: string; name: string; item: ChatQueued }) {
  const t = useT();
  const client = useQueryClient();
  const [text, setText] = useState<string | null>(null);
  const done = () => client.invalidateQueries({ queryKey: queryKeys.teamChat });
  const edit = useMutation({
    mutationFn: (body: string) => chatApi.edit(employeeId, item.message_id, body),
    onSuccess: () => setText(null),
    onError: (e) => toast("error", t("chat.notChanged"), failText(e)),
    onSettled: done,
  });
  const remove = useMutation({
    mutationFn: () => chatApi.remove(employeeId, item.message_id),
    onError: (e) => toast("error", t("chat.notRemoved"), failText(e)),
    onSettled: done,
  });
  // A held message is explained once, in the card below the thread.
  const status = item.state === "held" ? t("chat.queuedHeld") : item.state === "next_step" ? t("chat.deliveryNext", { name }) : null;

  if (text !== null) {
    const body = text.trim();
    return (
      <form
        className="queued-edit"
        onSubmit={(e) => {
          e.preventDefault();
          if (body !== "" && body !== item.body) edit.mutate(body);
          else setText(null);
        }}
      >
        <textarea value={text} aria-label={t("chat.editQueued")} rows={Math.min(6, text.split("\n").length + 1)} onChange={(e) => setText(e.target.value)} autoFocus />
        <div className="queued-actions">
          <Button size="sm" variant="ghost" onClick={() => setText(null)} disabled={edit.isPending}>
            {t("common.cancel")}
          </Button>
          <Button size="sm" variant="primary" type="submit" busy={edit.isPending} disabled={body === ""}>
            {t("common.save")}
          </Button>
        </div>
      </form>
    );
  }
  return (
    <div className="queued-line">
      <Clock3 size={13} aria-hidden />
      <span className="queued-status">{status ?? <WaitingWhy name={name} item={item} />}</span>
      <button type="button" className="queued-link" onClick={() => setText(item.body)} disabled={remove.isPending}>
        <Pencil size={12} aria-hidden />
        {t("chat.editQueued")}
      </button>
      <button type="button" className="queued-link" onClick={() => remove.mutate()} disabled={remove.isPending}>
        <Trash2 size={12} aria-hidden />
        {t("chat.removeQueued")}
      </button>
    </div>
  );
}

/** Waiting: why, when the app said; otherwise that it goes out when they can read it. */
function WaitingWhy({ name, item }: { name: string; item: ChatQueued }) {
  const t = useT();
  if (item.cause === null && item.reason === null) return <>{t("chat.deliveryWaiting", { name })}</>;
  return (
    <>
      {t("chat.queuedWaiting")} <Cause name={name} cause={item.cause} reason={item.reason} />
    </>
  );
}
