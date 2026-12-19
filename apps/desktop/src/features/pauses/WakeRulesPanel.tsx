/**
 * An employee's wake rules (CR-15): how many tasks they work on at once, and an
 * opt-in timer that starts their oldest assigned task, with a rest between
 * runs. Saving is audited and only a signed-in person may change them.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type ChangeEvent, useEffect, useState } from "react";
import { Button, ErrorState, Field, Panel, Skeleton, Switch } from "@/components/ui";
import { pausesApi, type WakeRules } from "@/lib/api-pauses";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { CONCURRENT_RUNS, MAX_COOLDOWN_SECONDS, WAKE_INTERVAL_MINUTES, wakeRulesValid } from "@/lib/wake-quiet";
import "./pauses.css";

const key = (employeeId: string) => ["org", "wake-rules", employeeId] as const;

export function WakeRulesPanel({ employeeId, disabled }: { employeeId: string; disabled?: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const saved = useQuery({ queryKey: key(employeeId), queryFn: () => pausesApi.wakeRules(employeeId) });
  const [draft, setDraft] = useState<WakeRules | null>(null);
  useEffect(() => setDraft(saved.data ?? null), [saved.data]);
  const save = useMutation({
    mutationFn: (rules: WakeRules) => pausesApi.setWakeRules(employeeId, rules),
    onSuccess: (change) => {
      client.setQueryData(key(employeeId), change.after);
      toast("success", t("pauses.wakeSaved"));
    },
    onError: (err) => toast("error", t("pauses.wakeSaveFailed"), err.message),
  });

  if (saved.error) return <ErrorState error={saved.error} title={t("pauses.wakeLoadFailed")} onRetry={() => void saved.refetch()} />;
  if (!draft || !saved.data) return <Skeleton lines={3} />;
  const valid = wakeRulesValid(draft);
  const dirty = JSON.stringify(draft) !== JSON.stringify(saved.data);
  const off = disabled || save.isPending;
  const num = (field: keyof Omit<WakeRules, "timer_enabled">) => (e: ChangeEvent<HTMLInputElement>) => setDraft({ ...draft, [field]: e.currentTarget.valueAsNumber });

  return (
    <Panel title={t("pauses.wakeTitle")}>
      <div className="pause-panel">
        <Switch checked={draft.timer_enabled} label={t("pauses.wakeTimer")} disabled={off} onChange={(on) => setDraft({ ...draft, timer_enabled: on })} />
        <p className="muted">{t("pauses.wakeTimerHint")}</p>
        <div className="wake-fields">
          <Field label={t("pauses.wakeInterval")}>
            {(p) => <input {...p} className="input wake-num" type="number" min={WAKE_INTERVAL_MINUTES.min} max={WAKE_INTERVAL_MINUTES.max} step={1} value={draft.timer_interval_minutes} disabled={off || !draft.timer_enabled} onChange={num("timer_interval_minutes")} />}
          </Field>
          <Field label={t("pauses.wakeCooldown")}>
            {(p) => <input {...p} className="input wake-num" type="number" min={0} max={MAX_COOLDOWN_SECONDS} step={1} value={draft.cooldown_seconds} disabled={off} onChange={num("cooldown_seconds")} />}
          </Field>
          <Field label={t("pauses.wakeConcurrent")}>
            {(p) => <input {...p} className="input wake-num" type="number" min={CONCURRENT_RUNS.min} max={CONCURRENT_RUNS.max} step={1} value={draft.max_concurrent_runs} disabled={off} onChange={num("max_concurrent_runs")} />}
          </Field>
        </div>
        {!valid && (
          <p className="field-error" role="alert">
            {t("pauses.wakeInvalid")}
          </p>
        )}
        <p className="faint">{t("pauses.wakeMentions")}</p>
        <div className="wake-actions">
          <Button size="sm" variant="ghost" disabled={!dirty || off} onClick={() => setDraft(saved.data)}>
            {t("pauses.discard")}
          </Button>
          <Button size="sm" disabled={!dirty || !valid || off} busy={save.isPending} onClick={() => save.mutate(draft)}>
            {t("common.save")}
          </Button>
        </div>
      </div>
    </Panel>
  );
}
