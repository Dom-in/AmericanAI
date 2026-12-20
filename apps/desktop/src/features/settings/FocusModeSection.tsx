import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { failText } from "@/components/LoadProblem";
import { Button, Field, Segmented, Switch } from "@/components/ui";
import { DIGEST_INTERVALS, FOCUS_MODES, REMIND_HOURS, notifyApi, type FocusMode, type NotifyPrefs } from "@/lib/api-notify";
import { formatClock } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { DEFAULT_REMIND_HOURS } from "@/lib/notify";
import { toast } from "@/lib/toast";

const STATUS_KEY = ["notify-digest-status"] as const;

interface Props {
  draft: NotifyPrefs;
  set: (patch: Partial<NotifyPrefs>) => void;
  /** The focus mode as saved, which is what the backend is doing now. */
  savedMode: FocusMode;
}

/** Focus mode, digest interval and stale-decision reminders (part of the notifications panel). */
export function FocusModeSection({ draft, set, savedMode }: Props) {
  const remind = draft.remind_after_hours;
  return (
    <>
      <fieldset className="stack notify-group">
        <legend className="field-label">{t("notifySettings.focusTitle")}</legend>
        <Segmented label={t("notifySettings.focusTitle")} value={draft.focus} options={FOCUS_MODES.map((m) => ({ value: m, label: t(`notifySettings.focus.${m}`) }))} onChange={(focus) => set({ focus })} />
        <p className="field-hint">{t(`notifySettings.focusHint.${draft.focus}`)}</p>
        {draft.focus !== "off" && <p className="field-hint">{t("notifySettings.focusAlways")}</p>}
        {draft.focus === "digest" && (
          <div className="stack notify-digest">
            <span className="field-label">{t("notifySettings.digestEvery")}</span>
            <Segmented label={t("notifySettings.digestEvery")} value={String(draft.digest_every_mins)} options={DIGEST_INTERVALS.map((m) => ({ value: String(m), label: t("notifySettings.everyMins", { n: m }) }))} onChange={(v) => set({ digest_every_mins: Number(v) })} />
            <p className="field-hint">{t("notifySettings.digestHint")}</p>
            {savedMode === "digest" && <DigestStatusRow />}
          </div>
        )}
      </fieldset>
      <fieldset className="stack notify-group">
        <legend className="field-label">{t("notifySettings.remindTitle")}</legend>
        <Switch label={t("notifySettings.remindEnabled")} checked={remind !== null} disabled={!draft.enabled} onChange={(v) => set({ remind_after_hours: v ? DEFAULT_REMIND_HOURS : null })} />
        {remind !== null && (
          <Field label={t("notifySettings.remindAfter")}>
            {(p) => (
              <select className="select notify-remind-select" value={remind} onChange={(e) => set({ remind_after_hours: Number(e.target.value) })} {...p}>
                {withCurrent(REMIND_HOURS, remind).map((h) => (
                  <option key={h} value={h}>
                    {plural("notifySettings.hours", h)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <p className="field-hint">{t("notifySettings.remindHint")}</p>
      </fieldset>
    </>
  );
}

/** The offered choices, plus a stored value that is not one of them (set elsewhere), so it is never shown wrongly. */
function withCurrent(options: readonly number[], current: number): number[] {
  return options.includes(current) ? [...options] : [...options, current].sort((a, b) => a - b);
}

/** What waits for the next digest, from the backend, with "Send now". */
function DigestStatusRow() {
  const client = useQueryClient();
  const status = useQuery({ queryKey: STATUS_KEY, queryFn: notifyApi.digestStatus, refetchInterval: 30_000, retry: false });
  const send = useMutation({
    mutationFn: notifyApi.digestNow,
    onSuccess: (sent) => {
      void client.invalidateQueries({ queryKey: STATUS_KEY });
      toast(sent ? "success" : "info", sent ? t("notifySettings.digestSent") : t("notifySettings.digestEmpty"));
    },
    onError: (e) => toast("error", t("notifySettings.digestSendFailed"), failText(e)),
  });
  if (status.error) return <p className="field-hint">{t("notifySettings.digestStatusFailed")}</p>;
  if (!status.data) return null;
  const { pending, due } = status.data;
  return (
    <div className="notify-digest-status">
      <p className="muted">{pending === 0 ? t("notifySettings.digestNothing") : due ? plural("notifySettings.digestPendingAt", pending, { time: formatClock(due) }) : plural("notifySettings.digestPending", pending)}</p>
      <Button size="sm" disabled={pending === 0} busy={send.isPending} onClick={() => send.mutate()}>
        {t("notifySettings.digestSendNow")}
      </Button>
    </div>
  );
}
