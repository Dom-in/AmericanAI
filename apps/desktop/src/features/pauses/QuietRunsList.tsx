/**
 * The quiet-run indicator (CR-13): running work of the company and how long
 * each task has gone without progress, amber then red at the company's
 * thresholds. Display only: nothing here stops, retries or reassigns work.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { pausesApi, type QuietThresholds } from "@/lib/api-pauses";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { MAX_QUIET_MINUTES, quietLevel, quietMinutes, quietThresholdsValid } from "@/lib/wake-quiet";

const REFRESH_MS = 30_000;

export function QuietRunsList({ companyId }: { companyId: string }) {
  const t = useT();
  const quiet = useQuery({ queryKey: [...queryKeys.work, "quiet", companyId], queryFn: () => pausesApi.quietRuns(companyId), refetchInterval: REFRESH_MS });
  // Re-evaluated on a client timer between refreshes, with the same rule as the backend.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 15_000);
    return () => window.clearInterval(id);
  }, []);
  if (quiet.error) return <ErrorState compact error={quiet.error} title={t("pauses.quietLoadFailed")} onRetry={() => void quiet.refetch()} />;
  if (quiet.isPending) return <Skeleton lines={1} />;
  const { thresholds, runs } = quiet.data;

  return (
    <section aria-labelledby={`pause-quiet-${companyId}`}>
      <h3 className="pause-subtitle" id={`pause-quiet-${companyId}`}>
        {t("pauses.quietTitle")}
      </h3>
      <p className="muted">{t("pauses.quietBody")}</p>
      {runs.length === 0 ? (
        <p className="faint">{t("pauses.quietNone")}</p>
      ) : (
        <ul className="pause-list">
          {runs.map((r) => {
            const level = quietLevel(thresholds, r.last_progress, now);
            return (
              <li key={r.task_id} className="pause-row">
                <Link to={`/tasks/${r.task_id}`} className="truncate">
                  {r.task_title}
                </Link>
                <span className="pause-row-end">
                  {level === "normal" ? (
                    <span className="faint">{t("pauses.quietProgress", { when: formatRelative(r.last_progress) })}</span>
                  ) : (
                    <Badge tone={level === "red" ? "danger" : "warn"}>{t("pauses.quietFor", { minutes: quietMinutes(r.last_progress, now) })}</Badge>
                  )}
                </span>
              </li>
            );
          })}
        </ul>
      )}
      <QuietThresholdsForm companyId={companyId} saved={thresholds} />
    </section>
  );
}

function QuietThresholdsForm({ companyId, saved }: { companyId: string; saved: QuietThresholds }) {
  const t = useT();
  const client = useQueryClient();
  const [draft, setDraft] = useState(saved);
  useEffect(() => setDraft(saved), [saved]);
  const save = useMutation({
    mutationFn: (next: QuietThresholds) => pausesApi.setQuietThresholds(companyId, next),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: [...queryKeys.work, "quiet", companyId] });
      toast("success", t("pauses.quietSaved"));
    },
    onError: (err) => toast("error", t("pauses.quietSaveFailed"), err.message),
  });
  const valid = quietThresholdsValid(draft);
  const dirty = draft.amber_minutes !== saved.amber_minutes || draft.red_minutes !== saved.red_minutes;

  return (
    <div className="wake-fields">
      <Field label={t("pauses.quietAmber")}>
        {(p) => <input {...p} className="input wake-num" type="number" min={1} max={MAX_QUIET_MINUTES} step={1} value={draft.amber_minutes} disabled={save.isPending} onChange={(e) => setDraft({ ...draft, amber_minutes: e.currentTarget.valueAsNumber })} />}
      </Field>
      <Field label={t("pauses.quietRed")} error={valid ? null : t("pauses.quietInvalid")}>
        {(p) => <input {...p} className="input wake-num" type="number" min={2} max={MAX_QUIET_MINUTES} step={1} value={draft.red_minutes} disabled={save.isPending} onChange={(e) => setDraft({ ...draft, red_minutes: e.currentTarget.valueAsNumber })} />}
      </Field>
      <Button size="sm" disabled={!dirty || !valid} busy={save.isPending} onClick={() => save.mutate(draft)}>
        {t("common.save")}
      </Button>
    </div>
  );
}
