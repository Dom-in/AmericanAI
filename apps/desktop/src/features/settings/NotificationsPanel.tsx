import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Field, Panel, Skeleton, Switch } from "@/components/ui";
import { NOTIFY_KIND_GROUPS, notifyApi, type NotifyGroup, type NotifyPrefs } from "@/lib/api-notify";
import { t } from "@/lib/i18n";
import { DEFAULT_QUIET_HOURS, inputToTime, kindPrefs, quietHoursValid, samePrefs, timeToInput, withKindToast } from "@/lib/notify";
import { toast } from "@/lib/toast";
import { FocusModeSection } from "./FocusModeSection";
import "./notifications.css";

const KEY = ["notify-prefs"] as const;
const GROUPS = Object.keys(NOTIFY_KIND_GROUPS) as NotifyGroup[];

/** Desktop notification preferences: on/off, focus mode and digest, reminders, quiet hours, critical bypass and each kind. */
export function NotificationsPanel() {
  const client = useQueryClient();
  const prefs = useQuery({ queryKey: KEY, queryFn: notifyApi.get, retry: false });
  const [draft, setDraft] = useState<NotifyPrefs | null>(null);
  useEffect(() => {
    if (prefs.data) setDraft(prefs.data);
  }, [prefs.data]);
  const save = useMutation({
    mutationFn: notifyApi.set,
    onSuccess: (saved) => {
      client.setQueryData(KEY, saved);
      setDraft(saved);
      toast("success", t("notifySettings.saved"));
    },
    onError: (e) => toast("error", t("notifySettings.saveFailed"), failText(e)),
  });

  if (prefs.error)
    return (
      <Panel
        title={t("notifySettings.title")}
        actions={
          <Button size="sm" busy={save.isPending} onClick={() => save.mutate(null)}>
            {t("notifySettings.reset")}
          </Button>
        }
      >
        <LoadProblem compact error={prefs.error} title={t("notifySettings.loadFailed")} onRetry={() => void prefs.refetch()} />
        <p className="field-hint">{t("notifySettings.resetHint")}</p>
      </Panel>
    );
  if (!draft || !prefs.data)
    return (
      <Panel title={t("notifySettings.title")}>
        <Skeleton lines={3} />
      </Panel>
    );

  const set = (patch: Partial<NotifyPrefs>) => setDraft({ ...draft, ...patch });
  const quiet = draft.quiet_hours;
  const valid = quietHoursValid(quiet);
  const dirty = !samePrefs(draft, prefs.data);
  const setTime = (which: "start" | "end", value: string) => {
    const time = inputToTime(value);
    if (time && quiet) set({ quiet_hours: { ...quiet, [which]: time } });
  };

  return (
    <Panel
      title={t("notifySettings.title")}
      actions={
        <Button size="sm" variant="primary" disabled={!dirty || !valid} busy={save.isPending} onClick={() => save.mutate(draft)}>
          {t("common.save")}
        </Button>
      }
    >
      <div className="form">
        <Switch label={t("notifySettings.enabled")} checked={draft.enabled} onChange={(v) => set({ enabled: v })} />
        <Switch label={t("notifySettings.suppressFocused")} checked={draft.suppress_when_focused} onChange={(v) => set({ suppress_when_focused: v })} />
        <FocusModeSection draft={draft} set={set} savedMode={prefs.data.focus} />
        <Switch label={t("notifySettings.quietHours")} checked={quiet !== null} onChange={(v) => set({ quiet_hours: v ? DEFAULT_QUIET_HOURS : null })} />
        {quiet && (
          <div className="form-row">
            <Field label={t("notifySettings.quietFrom")} error={valid ? null : t("notifySettings.quietSame")}>
              {(p) => <input className="input" type="time" value={timeToInput(quiet.start)} onChange={(e) => setTime("start", e.target.value)} {...p} />}
            </Field>
            <Field label={t("notifySettings.quietTo")} hint={t("notifySettings.quietHint")}>
              {(p) => <input className="input" type="time" value={timeToInput(quiet.end)} onChange={(e) => setTime("end", e.target.value)} {...p} />}
            </Field>
          </div>
        )}
        <Switch label={t("notifySettings.criticalBypass")} checked={draft.critical_bypasses_quiet_hours} onChange={(v) => set({ critical_bypasses_quiet_hours: v })} />
        <p className="field-hint">{t("notifySettings.criticalHint")}</p>
        {GROUPS.map((g) => (
          <fieldset key={g} className="stack notify-group">
            <legend className="field-label">{t(`notifySettings.group.${g}`)}</legend>
            {NOTIFY_KIND_GROUPS[g].map((k) => (
              <Switch key={k} label={t(`notifySettings.kind.${k}`)} checked={kindPrefs(draft, k).toast} disabled={!draft.enabled} onChange={(v) => setDraft(withKindToast(draft, k, v))} />
            ))}
          </fieldset>
        ))}
      </div>
    </Panel>
  );
}
