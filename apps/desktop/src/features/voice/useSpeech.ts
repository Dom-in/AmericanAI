import { useEffect, useRef, useSyncExternalStore } from "react";
import { voiceApi } from "@/lib/api-voice";
import { getLocale } from "@/lib/i18n";
import { useConversing } from "./conversing";
import { onVoiceEvent, useVoiceSettings } from "./data";
import { Speech, type SpeechState } from "./speech";

/** One voice for the whole window. */
export const speech = new Speech({
  start: () => voiceApi.speakStart(getLocale()),
  add: voiceApi.speakAdd,
  end: voiceApi.speakEnd,
  stop: voiceApi.speakStop,
});

let connected = false;
function subscribe(listener: () => void): () => void {
  if (!connected) {
    connected = true;
    onVoiceEvent((e) => speech.onEvent(e));
  }
  return speech.subscribe(listener);
}

export const useSpeech = (): SpeechState => useSyncExternalStore(subscribe, speech.get, speech.get);
/** Changes only for the message it is about, so a long conversation is not drawn again. */
export function useIsRead(key: string): boolean {
  const get = () => speech.get().key === key;
  return useSyncExternalStore(subscribe, get, get);
}

/** New answers are read aloud: always by the owner's choice, or while the conversation is held by voice. */
function useIsHeard(conversation: string): boolean {
  const byVoice = useConversing(conversation);
  return (useVoiceSettings().data?.speak_answers ?? false) || byVoice;
}

export interface Answer {
  id: string;
  at: string;
  /** Null for one that was stopped or failed. */
  text: string | null;
}

/**
 * Reads new answers of the open conversation aloud, if the owner switched that on. `answers`:
 * the finished ones, oldest first. New are those written since the conversation was opened,
 * not those that are loaded late.
 */
export function useSpeakNew(conversation: string, answers: readonly Answer[]): void {
  const on = useIsHeard(conversation);
  const opened = useRef(Date.now());
  const seen = useRef(new Set<string>());
  useEffect(() => {
    for (const a of answers) {
      if (seen.current.has(a.id)) continue;
      seen.current.add(a.id);
      if (!on || (Date.parse(a.at) < opened.current && !speech.isLive(conversation))) continue;
      if (a.text === null) speech.drop(conversation);
      else speech.complete(conversation, a.id, a.text);
    }
  }, [answers, conversation, on]);
}

/** The same for an answer while it is written; null when none is. */
export function useSpeakLive(conversation: string, text: string | null): void {
  const on = useIsHeard(conversation);
  const writing = text !== null;
  useEffect(() => {
    if (on && text !== null) speech.grow(conversation, text);
  }, [conversation, on, text]);
  useEffect(() => {
    if (writing) return () => speech.over(conversation);
  }, [conversation, writing]);
}
