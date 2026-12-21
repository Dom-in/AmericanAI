/** Recordings of voice messages: those not sent yet, by conversation, and those on sent messages. */
import { useQuery, type QueryClient } from "@tanstack/react-query";
import { useMemo, useSyncExternalStore } from "react";
import { hasBackend } from "@/lib/api";
import { attachmentsApi, type Attachment } from "@/lib/api-attachments";
import { voiceApi } from "@/lib/api-voice";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

const waiting = new Map<string, Attachment>();
const listeners = new Set<() => void>();
const changed = () => listeners.forEach((l) => l());

/** Kept while the owner looks at other conversations; the app drops unsent ones after a day. */
export const recordings = {
  get: (conversation: string): Attachment | null => waiting.get(conversation) ?? null,
  set(conversation: string, recording: Attachment): void {
    const before = waiting.get(conversation);
    waiting.set(conversation, recording);
    if (before && before.id !== recording.id) forget(before);
    changed();
  },
  /** It goes with the message being sent. */
  take(conversation: string): Attachment | null {
    const recording = recordings.get(conversation);
    waiting.delete(conversation);
    changed();
    return recording;
  },
  /** The owner does not want it. */
  discard(conversation: string): void {
    const recording = recordings.take(conversation);
    if (recording) forget(recording);
  },
};

function forget(recording: Attachment): void {
  attachmentsApi.remove(recording.id).catch((e: unknown) => console.warn("a recording was not deleted yet", e));
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};
export function useRecording(conversation: string): Attachment | null {
  const get = () => recordings.get(conversation);
  return useSyncExternalStore(subscribe, get, get);
}

const keyOf = (employeeId: string) => ["voice-messages", employeeId] as const;

/** One was deleted from a message, here or in a conversation with a model. */
export const recordingsChanged = (client: QueryClient): Promise<unknown> =>
  Promise.all([client.invalidateQueries({ queryKey: ["voice-messages"] }), client.invalidateQueries({ queryKey: ["attachments", "conversation"] })]);

/** The recordings on the messages to an employee, by message. */
export function useVoiceMessages(employeeId: string): ReadonlyMap<string, Attachment> {
  const found = useQuery({ queryKey: keyOf(employeeId), queryFn: () => voiceApi.messages(employeeId), enabled: hasBackend() });
  return useMemo(() => new Map((found.data ?? []).map((v) => [v.message_id, v.attachment])), [found.data]);
}

/** Puts a recording on the message that was just sent. The message is there either way. */
export async function keepRecording(client: QueryClient, employeeId: string, messageId: string, recording: Attachment): Promise<void> {
  try {
    await voiceApi.attachMessage(messageId, recording.id);
    await client.invalidateQueries({ queryKey: keyOf(employeeId) });
  } catch (e) {
    toast("error", t("voice.recordingNotSent"), e instanceof Error ? e.message : String(e));
  }
}
