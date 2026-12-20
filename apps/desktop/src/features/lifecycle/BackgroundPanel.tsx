import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { failText } from "@/components/LoadProblem";
import { ErrorState, Panel, Segmented, Skeleton, Switch } from "@/components/ui";
import { LIFECYCLE_KEY, ON_CLOSE, lifecycleApi, type AwakeState, type LifecyclePrefs } from "@/lib/api-lifecycle";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import "./lifecycle.css";

/** Settings: what closing does while work runs, and keeping the computer awake. Each change is saved at once. */
export function BackgroundPanel() {
  const client = useQueryClient();
  const status = useQuery({ queryKey: LIFECYCLE_KEY, queryFn: lifecycleApi.status, retry: false });
  const save = useMutation({
    mutationFn: lifecycleApi.setPrefs,
    onSuccess: (next) => client.setQueryData(LIFECYCLE_KEY, next),
    onError: (e) => toast("error", t("lifecycle.saveFailed"), failText(e)),
  });
  return (
    <Panel title={t("lifecycle.panelTitle")}>
      {status.error ? (
        <ErrorState compact error={status.error} onRetry={() => void status.refetch()} />
      ) : !status.data ? (
        <Skeleton lines={2} />
      ) : (
        <BackgroundPanelView prefs={status.data.prefs} awake={status.data.awake} onChange={(p) => save.mutate(p)} />
      )}
    </Panel>
  );
}

export function BackgroundPanelView({ prefs, awake, onChange }: { prefs: LifecyclePrefs; awake: AwakeState; onChange: (prefs: LifecyclePrefs) => void }) {
  return (
    <dl className="dl settings-dl">
      <dt>{t("lifecycle.onClose")}</dt>
      <dd>
        <Segmented label={t("lifecycle.onClose")} value={prefs.on_close} options={ON_CLOSE.map((v) => ({ value: v, label: t(`lifecycle.onClose.${v}`) }))} onChange={(on_close) => onChange({ ...prefs, on_close })} />
        <p className="field-hint">{t("lifecycle.onCloseHint")}</p>
      </dd>
      <dt>{t("lifecycle.sleep")}</dt>
      <dd>
        <Switch checked={prefs.keep_awake} onChange={(keep_awake) => onChange({ ...prefs, keep_awake })} label={t("lifecycle.keepAwake")} />
        <p className="field-hint">{t("lifecycle.keepAwakeHint")}</p>
        {prefs.keep_awake && awake.state !== "off" && (
          <p className="field-hint" role="status">
            <strong>{t(`lifecycle.awake.${awake.state}`)}</strong>
            {awake.state === "failed" && ` ${awake.reason}`}
          </p>
        )}
      </dd>
    </dl>
  );
}
