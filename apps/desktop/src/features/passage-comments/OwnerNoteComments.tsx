import { useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { failText } from "@/components/LoadProblem";
import { steerApi } from "@/lib/api-steer";
import { useT } from "@/lib/i18n";
import { STEER_KEY, reachText } from "@/lib/steer";
import { toast } from "@/lib/toast";
import { PassageComments } from "./PassageComments";

/**
 * Passage comments sent as one owner note to a task or run (`note_send`: a
 * signed-in person, checked and audited in Rust as `run.note`). The backend
 * refuses a note for a finished task, so render this only while it is open.
 * Sending starts no run: a note with no run working waits for the next one.
 */
export function OwnerNoteComments({ id, title, passages, runId, taskId, children }: { id: string; title: string; passages: readonly string[]; runId: string | null; taskId: string | null; children: ReactNode }) {
  const t = useT();
  const client = useQueryClient();
  const send = async (body: string) => {
    try {
      const sent = await steerApi.send({ run_id: runId, task_id: taskId, body });
      toast("success", t("passageComments.sent"), reachText(sent.reach));
    } catch (e) {
      toast("error", t("passageComments.failed"), failText(e));
      throw e;
    }
    void client.invalidateQueries({ queryKey: STEER_KEY });
  };
  return (
    <PassageComments id={id} title={title} passages={passages} onSend={send} hint={t("steer.guidanceOnly")}>
      {children}
    </PassageComments>
  );
}
