/**
 * What an employee reads before its next step, by kind, with "Compact now".
 *
 * Self-contained: give it a run, or an employee (then it follows the work
 * under way and shows nothing when there is none).
 *
 *   <ContextMeter target={{ employee: id }} />
 *   <ContextMeter target={{ run: id }} bare />   // no panel around it, e.g. in a chat side panel
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Panel } from "@/components/ui";
import { contextMeterApi, type ContextMeterData, type ContextTarget } from "@/lib/api-context-meter";
import { queryKeys } from "@/lib/events";
import { formatCompact, formatRelative } from "@/lib/format";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { runFinished } from "@/lib/work";
import { barWidth, shownShares } from "./logic";
import "./context-meter.css";

/** Under "work", so run events refresh it. */
const KEY = [...queryKeys.work, "context"] as const;
/** Steps inside a run announce nothing, so a working run is read again. */
const WORKING_REFRESH_MS = 10_000;

export function ContextMeter({ target, bare = false }: { target: ContextTarget; bare?: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const meter = useQuery({
    queryKey: [...KEY, target],
    queryFn: () => contextMeterApi.get(target),
    refetchInterval: (q) => (q.state.data?.executing ? WORKING_REFRESH_MS : false),
  });
  const compact = useMutation({
    mutationFn: (runId: string) => contextMeterApi.compact(runId),
    onSuccess: (done) => toast("success", t(`contextMeter.done.${done.when}`), t("contextMeter.frees", { tokens: formatCompact(done.frees_tokens) })),
    onError: (e) => toast("error", t("contextMeter.failed"), failText(e)),
    onSettled: () => void client.invalidateQueries({ queryKey: KEY }),
  });

  let body = null;
  if (meter.error) body = <LoadProblem error={meter.error} title={t("contextMeter.loadFailed")} onRetry={() => void meter.refetch()} />;
  else if (meter.data) body = <ContextMeterView data={meter.data} busy={compact.isPending} onCompact={() => compact.mutate(meter.data?.run_id ?? "")} />;
  if (!body) return null;
  return bare ? body : <Panel title={t("contextMeter.title")}>{body}</Panel>;
}

export function ContextMeterView({ data, busy, onCompact }: { data: ContextMeterData; busy: boolean; onCompact: () => void }) {
  const t = useT();
  const m = data.measure;
  if (!m) return <p className="muted">{t("contextMeter.outside")}</p>;
  const total = formatCompact(m.total_tokens);
  const ended = runFinished(data.status);
  return (
    <div className="context-meter">
      <p className="muted">{t("contextMeter.lead")}</p>
      <p className="context-meter-total">
        <strong className="num">
          {data.window_tokens ? t("contextMeter.totalOf", { total, limit: formatCompact(data.window_tokens) }) : t("contextMeter.total", { total })}
        </strong>
        {data.estimated && <span className="faint"> {t("contextMeter.estimate")}</span>}
        {!data.window_tokens && <span className="faint"> {t("contextMeter.limitUnknown")}</span>}
      </p>
      <dl className="context-meter-list">
        {shownShares(m).map((s) => (
          <div key={s.part} className="context-meter-row">
            <dt>{t(`contextMeter.part.${s.part}`)}</dt>
            <dd>
              <span className="context-meter-track" aria-hidden>
                <span className="context-meter-fill" style={{ inlineSize: barWidth(s.tokens, m.total_tokens) }} />
              </span>
              <span className="num">{formatCompact(s.tokens)}</span>
            </dd>
          </div>
        ))}
      </dl>
      {data.omitted_messages > 0 && <p className="muted">{plural("contextMeter.omitted", data.omitted_messages)}</p>}
      {data.compacted_at && <p className="faint">{t("contextMeter.compactedAt", { when: formatRelative(data.compacted_at) })}</p>}
      {!ended && (
        <div className="context-meter-action">
          {data.compact_requested ? (
            <p className="muted" role="status">
              {t("contextMeter.requested")}
            </p>
          ) : data.can_free_tokens !== null ? (
            <>
              <Button size="sm" busy={busy} onClick={onCompact}>
                {t("contextMeter.compact")}
              </Button>
              <span className="muted">
                {t("contextMeter.frees", { tokens: formatCompact(data.can_free_tokens) })} {t("contextMeter.compactHint")}
              </span>
            </>
          ) : (
            <p className="faint">{t("contextMeter.nothing")}</p>
          )}
        </div>
      )}
    </div>
  );
}
