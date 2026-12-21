import { useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { announce } from "@/lib/announce";
import type { Attachment } from "@/lib/api-attachments";
import { voiceApi } from "@/lib/api-voice";
import { t } from "@/lib/i18n";
import { onVoiceEvent } from "./data";
import { Talk, type OnWords, type TalkState } from "./talk";

export interface TalkHandle {
  talk: Talk;
  state: TalkState;
}

interface Options {
  /** The words, once they are written down. */
  onWords: OnWords;
  /** The same when the conversation was left before they were ready: keep them for later, never send them. */
  onLeft: (text: string, recording: Attachment | null) => void;
}

/** Speaking into one message box. The microphone closes when the box goes away. */
export function useTalk({ onWords, onLeft }: Options): TalkHandle {
  const latest = useRef({ onWords, onLeft });
  latest.current = { onWords, onLeft };
  const here = useRef(true);
  const talk = useMemo(() => new Talk(voiceApi, (text, how) => (here.current ? latest.current.onWords(text, how) : latest.current.onLeft(text, how.recording))), []);
  const state = useSyncExternalStore(talk.subscribe, talk.get, talk.get);

  useEffect(() => {
    here.current = true;
    const off = onVoiceEvent((e) => talk.onEvent(e));
    // Holding ends where the keys can no longer be seen being let go.
    const onBlur = () => talk.release(false);
    window.addEventListener("blur", onBlur);
    return () => {
      here.current = false;
      off();
      window.removeEventListener("blur", onBlur);
      if (talk.get().phase !== "writing") talk.cancel();
    };
  }, [talk]);

  const { phase, problem } = state;
  useEffect(() => {
    if (phase === "listening") announce(t("voice.listening"), "assertive");
    if (phase === "writing") announce(t("voice.writing"));
  }, [phase]);
  useEffect(() => {
    if (problem) announce(t(`voice.problem.${problem}`), "assertive");
  }, [problem]);

  return { talk, state };
}
