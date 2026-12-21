/** A speech download: how far it is, whether it works, and what went wrong. */
import { Button, Spinner } from "@/components/ui";
import { voiceApi, type VoicePack } from "@/lib/api-voice";
import { formatBytes } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { percent } from "./talk";

export function PackProgress({ pack }: { pack: VoicePack }) {
  const t = useT();
  if (pack.state === "downloading") {
    const at = percent(pack.done, pack.total);
    return (
      <div className="voice-progress">
        <progress value={at} max={100} aria-label={t("voice.downloading")} />
        <span className="num">{t("voice.downloaded", { done: formatBytes(pack.done), total: formatBytes(pack.total) })}</span>
        <Button size="sm" onClick={() => void voiceApi.cancelInstall()}>
          {t("common.cancel")}
        </Button>
      </div>
    );
  }
  if (pack.state === "checking")
    return (
      <p className="voice-progress">
        <Spinner label="" /> {t("voice.checking")}
      </p>
    );
  if (!pack.problem) return null;
  return (
    <p className="field-error" role="alert">
      {t(pack.id === "speaking" && pack.problem === "does_not_work" ? "voice.voicesDoNotWork" : `voice.packProblem.${pack.problem}`)}
    </p>
  );
}
