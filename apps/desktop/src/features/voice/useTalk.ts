import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { announce } from "@/lib/announce";
import type { Attachment } from "@/lib/api-attachments";
import { voiceApi } from "@/lib/api-voice";
import { t } from "@/lib/i18n";
import { onVoiceEvent } from "./data";
import { HandsFree, waitingWords, type HandsFreeState } from "./handsFree";
import { Talk, joinWords, type OnWords, type TalkState } from "./talk";
import { speech } from "./useSpeech";

export interface TalkHandle {
  talk: Talk;
  state: TalkState;
  /** The microphone that stays open, off until the owner switches it on. */
  hands: HandsFree;
  handsState: HandsFreeState;
  /** Words said hands-free that wait for the reply being written; "" when none do. */
  held: string;
}

interface Options {
  /** The words, once they are written down. */
  onWords: OnWords;
  /** The same when the conversation was left before they were ready: keep them for later, never send them. */
  onLeft: (text: string, recording: Attachment | null) => void;
  /** A reply is being written and nothing can be sent before it is finished. */
  busy?: boolean;
  /** The owner pressed Stop on that reply. */
  stopping?: boolean;
}

/** Speaking into one message box. The microphone closes when the box goes away. */
export function useTalk({ onWords, onLeft, busy = false, stopping = false }: Options): TalkHandle {
  const latest = useRef({ onWords, onLeft });
  latest.current = { onWords, onLeft };
  const here = useRef(true);
  const talk = useMemo(() => new Talk(voiceApi, (text, how) => (here.current ? latest.current.onWords(text, how) : latest.current.onLeft(text, how.recording))), []);
  const state = useSyncExternalStore(talk.subscribe, talk.get, talk.get);

  const [held, setHeld] = useState("");
  const heldNow = useRef("");
  const hands = useMemo(
    () =>
      new HandsFree(voiceApi, (text) => {
        // The owner took their turn: what was still waiting to be read is not read any more.
        speech.stop();
        heldNow.current = joinWords(heldNow.current, text);
        setHeld(heldNow.current);
      }),
    [],
  );
  const handsState = useSyncExternalStore(hands.subscribe, hands.get, hands.get);
  const next = waitingWords({ on: handsState.phase === "on", busy, stopping });
  useEffect(() => {
    if (held === "" || next === "wait") return;
    heldNow.current = "";
    setHeld("");
    latest.current.onWords(held, { send: next === "send", recording: null });
  }, [held, next]);

  useEffect(() => {
    here.current = true;
    const off = onVoiceEvent((e) => {
      talk.onEvent(e);
      hands.onEvent(e);
    });
    // Holding ends where the keys can no longer be seen being let go.
    const onBlur = () => talk.release(false);
    window.addEventListener("blur", onBlur);
    return () => {
      here.current = false;
      off();
      window.removeEventListener("blur", onBlur);
      if (talk.get().phase !== "writing") talk.cancel();
      hands.stop();
      if (heldNow.current) latest.current.onLeft(heldNow.current, null);
      heldNow.current = "";
    };
  }, [talk, hands]);

  const { phase, problem } = state;
  useEffect(() => {
    if (phase === "listening") announce(t("voice.listening"), "assertive");
    if (phase === "writing") announce(t("voice.writing"));
  }, [phase]);
  useEffect(() => {
    if (problem) announce(t(`voice.problem.${problem}`), "assertive");
  }, [problem]);

  const { phase: handsPhase } = handsState;
  useEffect(() => {
    if (handsPhase === "on") announce(t("voice.listening"), "assertive");
  }, [handsPhase]);

  return { talk, state, hands, handsState, held };
}
