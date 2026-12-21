/** In Settings, Voice: hearing the answers. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Play, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, Field, Panel, Status, Switch } from "@/components/ui";
import { toAppError } from "@/lib/api";
import { voiceApi, type VoiceSettings } from "@/lib/api-voice";
import { formatBytes } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { toast } from "@/lib/toast";
import { VOICES_KEY, VOICE_SETTINGS_KEY, useVoicePack, useVoiceSettings } from "./data";
import { PackProgress } from "./PackProgress";
import { SpeakSetup } from "./SpeakSetup";
import { SpeedSelect } from "./SpeedSelect";
import { Sources } from "./TalkSetup";
import { speech } from "./useSpeech";
import "./voice.css";

export function SpeakPanel() {
  const t = useT();
  const client = useQueryClient();
  const pack = useVoicePack("speaking");
  const settings = useVoiceSettings().data;
  const voices = useQuery({ queryKey: VOICES_KEY, queryFn: voiceApi.voices }).data;
  /** Setting up; "answers": because the switch was pressed. */
  const [setup, setSetup] = useState<"voice" | "answers" | null>(null);
  const [deleting, setDeleting] = useState(false);
  const failed = (e: unknown) => toast("error", errorText(toAppError(e), t));
  const save = useMutation({ mutationFn: (s: VoiceSettings) => voiceApi.setSettings(s), onSuccess: (s) => client.setQueryData(VOICE_SETTINGS_KEY, s), onError: failed });
  const remove = useMutation({ mutationFn: () => voiceApi.remove("speaking"), onSettled: () => setDeleting(false), onError: failed });
  if (!pack || !settings) return null;
  const change = (next: Partial<VoiceSettings>) => save.mutate({ ...settings, ...next });
  const naturalReady = pack.state === "ready";
  const chosen = settings.voice;
  // A chosen voice that is not there now, such as after deleting the download, still shows.
  const listed = (naturalReady && chosen?.startsWith("natural:")) || voices?.windows.some((v) => `windows:${v.id}` === chosen);

  return (
    <Panel title={t("voice.speakTitle")}>
      <div className="voice-panel">
        <p>{t("voice.speakWhat")}</p>
        <div>
          <Switch checked={settings.speak_answers} disabled={save.isPending} onChange={(on) => (on && !chosen ? setSetup("answers") : change({ speak_answers: on }))} label={t("voice.speakNew")} />
          <p className="field-hint">{t("voice.speakNewHint")}</p>
        </div>
        {chosen ? (
          <div className="voice-fields">
            <Field label={t("voice.voice")}>
              {(p) => (
                <select className="select" value={chosen} disabled={save.isPending} onChange={(e) => change({ voice: e.target.value })} {...p}>
                  {!listed && <option value={chosen}>{t("voice.voiceGone")}</option>}
                  {naturalReady && (
                    <optgroup label={t("voice.natural")}>
                      {voices?.natural.map((v) => (
                        <option key={v} value={`natural:${v}`}>
                          {t(v.startsWith("F") ? "voice.woman" : "voice.man", { n: v.slice(1) })}
                        </option>
                      ))}
                    </optgroup>
                  )}
                  {voices && voices.windows.length > 0 && (
                    <optgroup label={t("voice.windowsVoices")}>
                      {voices.windows.map((v) => (
                        <option key={v.id} value={`windows:${v.id}`}>
                          {v.name} ({v.language})
                        </option>
                      ))}
                    </optgroup>
                  )}
                </select>
              )}
            </Field>
            <Field label={t("voice.speed")}>{(p) => <SpeedSelect value={settings.speed} onChange={(speed) => change({ speed })} id={p.id} />}</Field>
            <Button icon={Play} disabled={save.isPending} onClick={() => speech.say("example", t("voice.exampleText"))}>
              {t("voice.example")}
            </Button>
          </div>
        ) : (
          <div className="toolbar">
            <Button onClick={() => setSetup("voice")}>{t("voice.chooseVoice")}</Button>
          </div>
        )}
        {chosen && (
          <div className="toolbar">
            {naturalReady ? (
              <>
                <Status tone={pack.problem ? "warn" : "ok"}>{t("voice.naturalInstalled", { size: formatBytes(pack.download_bytes) })}</Status>
                <Button size="sm" icon={Trash2} onClick={() => setDeleting(true)}>
                  {t("voice.delete")}
                </Button>
              </>
            ) : (
              pack.state === "missing" && (
                <Button icon={Download} onClick={() => setSetup("voice")}>
                  {t("voice.getNatural")}
                </Button>
              )
            )}
          </div>
        )}
        {!setup && <PackProgress pack={pack} />}
        {naturalReady && <Sources pack={pack} />}
      </div>
      {setup && <SpeakSetup onClose={() => setSetup(null)} onReady={() => setSetup(null)} andSpeakAnswers={setup === "answers"} />}
      <ConfirmDialog open={deleting} onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} busy={remove.isPending} title={t("voice.deleteVoicesTitle")} confirmLabel={t("voice.delete")} danger>
        {t("voice.deleteVoicesWhat", { size: formatBytes(pack.download_bytes) })}
      </ConfirmDialog>
    </Panel>
  );
}
