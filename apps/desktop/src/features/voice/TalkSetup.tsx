/** Before the first use: what talking does, where the sound goes, and what is downloaded. */
import { Download } from "lucide-react";
import { useMutation } from "@tanstack/react-query";
import { Dialog } from "@/components/Dialog";
import { Button, Kbd } from "@/components/ui";
import { toAppError } from "@/lib/api";
import { voiceApi, type VoicePack } from "@/lib/api-voice";
import { formatBytes } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { PackProgress } from "./PackProgress";
import { TALK_KEYS } from "./talk";

/** Which button asked: each says what it does itself. */
export type TalkUse = "talk" | "record" | "converse";

const SETUP_TEXT: Record<TalkUse, { title: string; what: string }> = {
  talk: { title: "voice.setupTitle", what: "voice.setupWhat" },
  record: { title: "voice.setupTitleRecord", what: "voice.setupWhatRecord" },
  converse: { title: "voice.setupTitleConverse", what: "voice.setupWhatConverse" },
};

export function TalkSetup({ pack, use = "talk", onClose }: { pack: VoicePack; use?: TalkUse; onClose: () => void }) {
  const t = useT();
  const install = useMutation({ mutationFn: () => voiceApi.install(pack.id) });
  const works = pack.state === "ready" && pack.problem === null;
  const size = formatBytes(pack.missing_bytes || pack.download_bytes);

  return (
    <Dialog
      open
      onClose={onClose}
      title={t(SETUP_TEXT[use].title)}
      footer={
        works ? (
          <Button variant="primary" onClick={onClose} data-autofocus>
            {t("voice.done")}
          </Button>
        ) : (
          <>
            <Button variant="ghost" onClick={onClose}>
              {t(pack.state === "missing" ? "voice.notNow" : "common.close")}
            </Button>
            {pack.state === "missing" && (
              <Button variant="primary" icon={Download} busy={install.isPending} onClick={() => install.mutate()} data-autofocus>
                {t("voice.download", { size })}
              </Button>
            )}
          </>
        )
      }
    >
      <div className="voice-setup">
        {works ? (
          <p role="status">
            {t("voice.ready")} <Kbd>{TALK_KEYS}</Kbd>
          </p>
        ) : (
          <>
            <p>{t(SETUP_TEXT[use].what)}</p>
            <p>{t("voice.staysHere")}</p>
            <p>{t("voice.whatIsKept")}</p>
            {pack.state === "missing" && <p>{t("voice.setupDownload", { size })}</p>}
          </>
        )}
        <PackProgress pack={pack} />
        {pack.state === "downloading" && <p className="field-hint">{t("voice.closeAllowed")}</p>}
        {install.error && (
          <p className="field-error" role="alert">
            {errorText(toAppError(install.error), t)}
          </p>
        )}
        {!works && <Sources pack={pack} />}
      </div>
    </Dialog>
  );
}

/** Who made what is downloaded, and under which licence. */
export function Sources({ pack }: { pack: VoicePack }) {
  const t = useT();
  return (
    <details className="voice-sources">
      <summary>{t("voice.sources")}</summary>
      <ul>
        {pack.sources.map((s, i) => (
          <li key={s.name}>
            <strong>{s.name}</strong> <span className="faint">{s.author}</span>
            <span className="voice-source-links">
              <button type="button" className="link-btn" onClick={() => void voiceApi.openPage(pack.id, i, "source")}>
                {t("voice.sourcePage")}
              </button>
              <button type="button" className="link-btn" onClick={() => void voiceApi.openPage(pack.id, i, "licence")}>
                {t("voice.licence", { licence: s.licence })}
              </button>
            </span>
          </li>
        ))}
      </ul>
      <p className="field-hint">{t("voice.checked")}</p>
    </details>
  );
}
