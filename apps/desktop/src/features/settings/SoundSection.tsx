import { useMutation } from "@tanstack/react-query";
import { failText } from "@/components/LoadProblem";
import { Button, Switch } from "@/components/ui";
import { notifyApi, type NotifyPrefs } from "@/lib/api-notify";
import { t } from "@/lib/i18n";
import { inQuietHours, samePrefs } from "@/lib/notify";
import { toast } from "@/lib/toast";

/** What to say after a test: it made a sound, or why it did not. */
export function testResult(sounded: boolean, saved: NotifyPrefs, now: Date): string {
  if (sounded) return t("notifySound.sentWithSound");
  if (!saved.sound) return t("notifySound.sentSoundOff");
  return inQuietHours(saved.quiet_hours, now) ? t("notifySound.sentQuiet") : t("notifySound.sentSilent");
}

interface Props {
  draft: NotifyPrefs;
  /** What the backend uses now; the test follows these, not the draft. */
  saved: NotifyPrefs;
  set: (patch: Partial<NotifyPrefs>) => void;
}

/** The sound switch and "Send a test notification" (part of the notifications panel). */
export function SoundSection({ draft, saved, set }: Props) {
  const unsaved = !samePrefs(draft, saved);
  const test = useMutation({
    mutationFn: () => notifyApi.test(t("notifySound.testTitle"), t("notifySound.testBody")),
    onSuccess: (sounded) => toast("success", t("notifySound.sent"), testResult(sounded, saved, new Date())),
    onError: (e) => toast("error", t("notifySound.failed"), failText(e)),
  });
  return (
    <div className="stack notify-group">
      <Switch label={t("notifySound.play")} checked={draft.sound} disabled={!draft.enabled} onChange={(sound) => set({ sound })} />
      <p className="field-hint">{t("notifySound.hint")}</p>
      <div className="notify-test">
        <Button size="sm" busy={test.isPending} disabled={unsaved || !saved.enabled} onClick={() => test.mutate()}>
          {t("notifySound.test")}
        </Button>
        {unsaved ? <span className="field-hint">{t("notifySound.saveFirst")}</span> : !saved.enabled && <span className="field-hint">{t("notifySound.turnOnFirst")}</span>}
      </div>
    </div>
  );
}
