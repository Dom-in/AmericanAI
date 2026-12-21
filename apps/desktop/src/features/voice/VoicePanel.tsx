/** In Settings, Voice: the download, and what happens with the words. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Download, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, Kbd, Panel, Status, Switch } from "@/components/ui";
import { toAppError } from "@/lib/api";
import { voiceApi, type VoiceSettings } from "@/lib/api-voice";
import { formatBytes } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { toast } from "@/lib/toast";
import { VOICE_SETTINGS_KEY, useVoicePack, useVoiceSettings } from "./data";
import { PackProgress } from "./PackProgress";
import { TALK_KEYS } from "./talk";
import { Sources, TalkSetup } from "./TalkSetup";
import "./voice.css";

export function VoicePanel() {
  const t = useT();
  const client = useQueryClient();
  const pack = useVoicePack("hearing");
  const settings = useVoiceSettings();
  const [setup, setSetup] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const failed = (e: unknown) => toast("error", errorText(toAppError(e), t));
  const save = useMutation({ mutationFn: (s: VoiceSettings) => voiceApi.setSettings(s), onSuccess: (s) => client.setQueryData(VOICE_SETTINGS_KEY, s), onError: failed });
  const remove = useMutation({ mutationFn: () => voiceApi.remove("hearing"), onSettled: () => setDeleting(false), onError: failed });
  if (!pack) return null;

  return (
    <Panel title={t("voice.title")}>
      <div className="voice-panel">
        <p>
          {t("voice.panelWhat")} <Kbd>{TALK_KEYS}</Kbd>
        </p>
        <p className="muted">{t("voice.staysHere")}</p>
        <div className="toolbar">
          {pack.state === "ready" && (
            <>
              <Status tone={pack.problem ? "warn" : "ok"}>{t("voice.installed", { size: formatBytes(pack.download_bytes) })}</Status>
              <Button size="sm" icon={Trash2} onClick={() => setDeleting(true)}>
                {t("voice.delete")}
              </Button>
            </>
          )}
          {pack.state === "missing" && (
            <Button icon={Download} onClick={() => setSetup(true)}>
              {t("voice.setUp")}
            </Button>
          )}
        </div>
        {!setup && <PackProgress pack={pack} />}
        {settings.data && (
          <div>
            <Switch checked={settings.data.check_before_sending} disabled={save.isPending} onChange={(check_before_sending) => save.mutate({ ...settings.data, check_before_sending })} label={t("voice.checkFirst")} />
            <p className="field-hint">{t("voice.checkFirstHint")}</p>
          </div>
        )}
        {pack.state === "ready" && <Sources pack={pack} />}
      </div>
      {setup && <TalkSetup pack={pack} onClose={() => setSetup(false)} />}
      <ConfirmDialog open={deleting} onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} busy={remove.isPending} title={t("voice.deleteTitle")} confirmLabel={t("voice.delete")} danger>
        {t("voice.deleteWhat", { size: formatBytes(pack.download_bytes) })}
      </ConfirmDialog>
    </Panel>
  );
}
