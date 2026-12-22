/**
 * "Remember this as a lesson?" on the owner's own message to an employee who has finished work.
 * Pressing it opens the words to check and change; nothing is learned before "Remember" is pressed.
 */
import { GraduationCap } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Dialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import type { ChatMessage } from "@/lib/api-chat";
import { LESSON_MAX_CHARS, learnedApi, type ChatWork } from "@/lib/api-learned";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { splitQuote } from "@/features/chat-tools/quote";
import "./learned.css";

export const useChatLessons = (employeeId: string, enabled: boolean) => useQuery({ queryKey: queryKeys.chatLessons(employeeId), queryFn: () => learnedApi.chat(employeeId), enabled });

/** Under a message: the offer on the latest one, or that it is a lesson already. */
export function RememberLine({ done, onRemember }: { done: boolean; onRemember: () => void }) {
  return (
    <p className="remember-line">
      <GraduationCap size={13} aria-hidden />
      {done ? (
        <span>
          {t("learned.chat.done")} <Link to="/learned">{t("learned.noteLink")}</Link>
        </span>
      ) : (
        <button type="button" className="link-btn" onClick={onRemember}>
          {t("learned.chat.ask")}
        </button>
      )}
    </p>
  );
}

export function RememberDialog({ message, work, employeeId, name, onClose }: { message: ChatMessage; work: readonly ChatWork[]; employeeId: string; name: string; onClose: () => void }) {
  const client = useQueryClient();
  const [text, setText] = useState(() => splitQuote(message).text.trim());
  const [task, setTask] = useState(work[0]?.task_id ?? "");
  const add = useMutation({
    mutationFn: () => learnedApi.fromChat(employeeId, message.id, task, text.trim()),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", t("learned.chat.saved", { name }));
      onClose();
    },
    onError: (e) => toast("error", t("learned.chat.failed"), failText(e)),
  });
  const length = [...text.trim()].length;
  const tooLong = length > LESSON_MAX_CHARS;
  const ready = length > 0 && !tooLong && task !== "";
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready && !add.isPending) add.mutate();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("learned.chat.ask")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="remember-form" busy={add.isPending} disabled={!ready}>
            {t("learned.chat.remember")}
          </Button>
        </>
      }
    >
      <form id="remember-form" className="form" onSubmit={submit}>
        <Field label={t("learned.changeLabel", { name })} hint={t("learned.changeHint")} error={tooLong ? t("learned.tooLong", { max: LESSON_MAX_CHARS }) : undefined}>
          {(p) => <textarea className="textarea" rows={5} value={text} onChange={(e) => setText(e.target.value)} data-autofocus {...p} />}
        </Field>
        <Field label={t("learned.chat.about")}>
          {(p) => (
            <select className="select" value={task} onChange={(e) => setTask(e.target.value)} {...p}>
              {work.map((w) => (
                <option key={w.task_id} value={w.task_id}>
                  {w.title}
                </option>
              ))}
            </select>
          )}
        </Field>
      </form>
    </Dialog>
  );
}
