/** Before something is read aloud for the first time: which voice, and what it needs. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import { toAppError } from "@/lib/api";
import { voiceApi, type VoiceSettings } from "@/lib/api-voice";
import { formatBytes } from "@/lib/format";
import { useLocale, useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { VOICES_KEY, VOICE_SETTINGS_KEY, useVoicePack, useVoiceSettings } from "./data";
import { PackProgress } from "./PackProgress";
import { Sources } from "./TalkSetup";

interface Props {
  onClose: () => void;
  /** A voice is chosen and works. */
  onReady: () => void;
  /** Also switched on with the choice. */
  andSpeakAnswers?: boolean;
}

export function SpeakSetup({ onClose, onReady, andSpeakAnswers = false }: Props) {
  const t = useT();
  const locale = useLocale();
  const client = useQueryClient();
  const pack = useVoicePack("speaking");
  const settings = useVoiceSettings().data;
  const voices = useQuery({ queryKey: VOICES_KEY, queryFn: voiceApi.voices }).data;
  const install = useMutation({ mutationFn: () => voiceApi.install("speaking") });
  const choose = useMutation({
    mutationFn: (voice: string) => voiceApi.setSettings({ ...(settings as VoiceSettings), voice, speak_answers: andSpeakAnswers || settings!.speak_answers }),
    onSuccess: (s) => {
      client.setQueryData(VOICE_SETTINGS_KEY, s);
      onReady();
    },
  });
  if (!pack || !settings) return null;
  const language = locale.split("-")[0];
  const windows = voices?.windows.find((v) => v.language.split("-")[0] === language);
  const size = formatBytes(pack.missing_bytes || pack.download_bytes);
  const works = pack.state === "ready" && pack.problem === null;
  const error = install.error ?? choose.error;

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("voice.speakTitle")}
      footer={
        <Button variant="ghost" onClick={onClose}>
          {t(pack.state === "downloading" ? "common.close" : "voice.notNow")}
        </Button>
      }
    >
      <div className="voice-setup">
        <p>{t("voice.speakWhat")}</p>
        <section className="voice-choice">
          <h3>{t("voice.natural")}</h3>
          <p>{t("voice.naturalWhat")}</p>
          {pack.state === "missing" && <p className="field-hint">{t("voice.naturalDownload", { size })}</p>}
          <PackProgress pack={pack} />
          {pack.state === "downloading" && <p className="field-hint">{t("voice.closeAllowed")}</p>}
          {pack.state === "missing" && (
            <Button variant="primary" icon={Download} busy={install.isPending} onClick={() => install.mutate()} data-autofocus>
              {t("voice.download", { size })}
            </Button>
          )}
          {works && (
            <Button variant="primary" busy={choose.isPending} onClick={() => choose.mutate("natural:F1")} data-autofocus>
              {t("voice.useNatural")}
            </Button>
          )}
          <Sources pack={pack} />
        </section>
        {windows && (
          <section className="voice-choice">
            <h3>{t("voice.windowsVoices")}</h3>
            <p>{t("voice.windowsWhat")}</p>
            <Button busy={choose.isPending} onClick={() => choose.mutate(`windows:${windows.id}`)}>
              {t("voice.useVoice", { name: windows.name })}
            </Button>
          </section>
        )}
        {error && (
          <p className="field-error" role="alert">
            {errorText(toAppError(error), t)}
          </p>
        )}
      </div>
    </Dialog>
  );
}
