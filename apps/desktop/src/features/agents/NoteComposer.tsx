import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Send } from "lucide-react";
import { useState } from "react";
import { failText } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { MAX_NOTE_CHARS, steerApi, type SentNote } from "@/lib/api-steer";
import { t } from "@/lib/i18n";
import { STEER_KEY, reachText } from "@/lib/steer";
import { toast } from "@/lib/toast";

/**
 * Send a note to a run, or to a task's next run. The run reads it at its
 * next step boundary, never mid tool call. Only a signed-in person can send
 * one (the backend checks) and every note is audited. A note never changes
 * what the employee is allowed to do.
 */
export function NoteComposer({ runId, taskId, hint }: { runId: string | null; taskId: string | null; hint: string }) {
  const client = useQueryClient();
  const [body, setBody] = useState("");
  const text = body.trim();
  const tooLong = text.length > MAX_NOTE_CHARS;
  const send = useMutation({
    mutationFn: () => steerApi.send({ run_id: runId, task_id: taskId, body: text }),
    onSuccess: (sent: SentNote) => {
      toast("success", t("steer.sent"), reachText(sent.reach));
      setBody("");
      void client.invalidateQueries({ queryKey: STEER_KEY });
    },
    onError: (e) => toast("error", t("steer.failed"), failText(e)),
  });
  return (
    <form
      className="note-composer"
      onSubmit={(e) => {
        e.preventDefault();
        if (text && !tooLong) send.mutate();
      }}
    >
      <Field label={t("steer.label")} hint={hint} error={tooLong ? t("steer.tooLong", { max: MAX_NOTE_CHARS }) : undefined}>
        {(fp) => (
          <textarea
            className="textarea"
            rows={2}
            value={body}
            placeholder={t("steer.placeholder")}
            onChange={(e) => setBody(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && text && !tooLong) {
                e.preventDefault();
                send.mutate();
              }
            }}
            {...fp}
          />
        )}
      </Field>
      <div className="row-actions">
        <span className="faint">{t("steer.guidanceOnly")}</span>
        <Button type="submit" size="sm" icon={Send} why={!text && t("whyOff.write")} disabled={tooLong} busy={send.isPending}>
          {t("steer.send")}
        </Button>
      </div>
    </form>
  );
}
