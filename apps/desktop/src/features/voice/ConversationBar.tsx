/** A conversation held by voice: hold to talk or hands-free, how fast the answers are read, stop, and leave. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Settings, Square, X } from "lucide-react";
import { useEffect } from "react";
import { Button, IconButton, Kbd, Switch } from "@/components/ui";
import { toAppError } from "@/lib/api";
import { voiceApi } from "@/lib/api-voice";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { toast } from "@/lib/toast";
import { conversing } from "./conversing";
import { VOICE_SETTINGS_KEY, useVoiceSettings } from "./data";
import { SpeedSelect } from "./SpeedSelect";
import { TalkButton } from "./TalkButton";
import { TALK_KEYS } from "./talk";
import { speech, useSpeech } from "./useSpeech";
import type { TalkHandle } from "./useTalk";
import "./voice.css";

interface Props {
  conversationId: string;
  handle: TalkHandle;
  /** Nothing can be sent at all right now. */
  disabled?: boolean;
}

export function ConversationBar({ conversationId, handle, disabled = false }: Props) {
  const t = useT();
  const client = useQueryClient();
  const { talk, state, hands, handsState, held } = handle;
  const { phase: voice } = useSpeech();
  const settings = useVoiceSettings().data;
  const save = useMutation({ mutationFn: voiceApi.setSettings, onSuccess: (s) => client.setQueryData(VOICE_SETTINGS_KEY, s) });

  // Leaving the conversation ends it: no open microphone and no voice without this bar.
  useEffect(() => {
    conversing.open(conversationId);
    return () => {
      hands.stop();
      speech.stop();
      conversing.close(conversationId);
    };
  }, [conversationId, hands]);
  useEffect(() => {
    if (disabled) hands.stop();
  }, [disabled, hands]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || talk.get().phase !== "idle" || document.querySelector("dialog[open]")) return;
      // Only this, and not also "stop the reply".
      e.preventDefault();
      e.stopImmediatePropagation();
      conversing.close(conversationId);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [conversationId, talk]);

  const on = handsState.phase !== "off";
  /** Without headphones nothing is taken from the microphone while an answer is heard. */
  const deaf = voice === "speaking" && !settings?.headphones;
  const { problem } = handsState;
  const status = () => {
    if (on && handsState.turn !== "waiting") return t(handsState.turn === "speaking" ? "voice.hearsYou" : "voice.writing");
    if (voice !== "idle") return t(voice === "speaking" ? "voice.answering" : "voice.preparing");
    if (on) return t(handsState.phase === "opening" ? "voice.opening" : "voice.listening");
    return t("voice.yourTurn");
  };

  return (
    <section className="talk-bar" aria-label={t("voice.converse")}>
      <div className="talk-bar-row">
        {on ? <span className="talk-bar-level" aria-hidden style={{ transform: `scale(${1 + (deaf ? 0 : handsState.level * 0.6)})` }} /> : <TalkButton talk={talk} state={state} disabled={disabled} />}
        <p className="talk-bar-status">
          <strong>{status()}</strong>
          {!on && voice === "idle" && <Kbd>{TALK_KEYS}</Kbd>}
        </p>
        <Switch checked={on} onChange={(wanted) => (wanted ? void hands.start() : hands.stop())} label={t("voice.handsFree")} disabled={disabled || state.phase !== "idle"} />
        {settings && <SpeedSelect value={settings.speed} onChange={(speed) => save.mutate({ ...settings, speed })} label={t("voice.speed")} />}
        {on && voice !== "idle" ? (
          <Button size="sm" icon={Square} onClick={() => speech.stop()}>
            {t("voice.interrupt")}
          </Button>
        ) : (
          <IconButton icon={Square} label={t("voice.stopReading")} disabled={voice === "idle"} onClick={() => speech.stop()} />
        )}
        <IconButton icon={X} label={t("voice.converseEnd")} onClick={() => conversing.close(conversationId)} />
      </div>
      {held && <p className="talk-bar-note">{t("voice.heldWords", { text: held })}</p>}
      {problem ? (
        <div className="talk-bar-note is-problem" role="alert">
          {t(problem === "quiet" || problem === "microphone_lost" ? `voice.hands.${problem}` : `voice.problem.${problem}`)}
          {problem === "microphone_refused" && (
            <Button size="sm" icon={Settings} onClick={() => voiceApi.openMicrophoneSettings().catch((e: unknown) => toast("error", errorText(toAppError(e), t)))}>
              {t("voice.openWindowsSettings")}
            </Button>
          )}
        </div>
      ) : (
        <div className="talk-bar-note">
          <p>{t(!on ? "voice.handsOffNote" : settings?.headphones ? "voice.headphonesNote" : "voice.handsOnNote")}</p>
          {on && settings && <Switch checked={settings.headphones} disabled={save.isPending} onChange={(headphones) => save.mutate({ ...settings, headphones })} label={t("voice.headphones")} />}
        </div>
      )}
    </section>
  );
}
