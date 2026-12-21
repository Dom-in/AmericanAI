/** Under every page while something is read aloud: that it is, how fast, and stop. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Square, Volume2, X } from "lucide-react";
import { useEffect } from "react";
import { Link } from "react-router";
import { Button, IconButton, Spinner } from "@/components/ui";
import { announce } from "@/lib/announce";
import { voiceApi } from "@/lib/api-voice";
import { useT } from "@/lib/i18n";
import { VOICE_SETTINGS_KEY, useVoiceSettings } from "./data";
import { useAnyConversing } from "./conversing";
import { SpeakSetup } from "./SpeakSetup";
import { SpeedSelect } from "./SpeedSelect";
import { speech, useSpeech } from "./useSpeech";
import "./voice.css";

export function SpeakingBar() {
  const t = useT();
  const client = useQueryClient();
  const { phase, problem, asking } = useSpeech();
  const settings = useVoiceSettings();
  const conversing = useAnyConversing();
  const save = useMutation({ mutationFn: voiceApi.setSettings, onSuccess: (s) => client.setQueryData(VOICE_SETTINGS_KEY, s) });
  useEffect(() => {
    if (problem) announce(t(`voice.speakProblem.${problem}`), "assertive");
  }, [problem, t]);

  if (asking) return <SpeakSetup onClose={() => speech.dismiss()} onReady={() => speech.say(asking.key, asking.text)} />;
  if (problem)
    return (
      <div className="speaking-bar is-problem">
        <p>{t(`voice.speakProblem.${problem}`)}</p>
        {(problem === "no_voice_for_language" || problem === "not_installed") && (
          <Link to="/settings?tab=app" className="link-btn" onClick={() => speech.dismiss()}>
            {t("voice.voiceSettings")}
          </Link>
        )}
        <IconButton icon={X} label={t("common.close")} onClick={() => speech.dismiss()} />
      </div>
    );
  // A conversation held by voice has its own bar.
  if (phase === "idle" || conversing) return null;
  return (
    <section className="speaking-bar" aria-label={t("voice.reading")}>
      {phase === "preparing" ? <Spinner label="" /> : <Volume2 size={16} aria-hidden />}
      <p>{t(phase === "preparing" ? "voice.preparing" : "voice.reading")}</p>
      {settings.data && <SpeedSelect value={settings.data.speed} onChange={(speed) => save.mutate({ ...settings.data, speed })} label={t("voice.speed")} />}
      <Button size="sm" icon={Square} onClick={() => speech.stop()}>
        {t("voice.stopReading")}
      </Button>
    </section>
  );
}
