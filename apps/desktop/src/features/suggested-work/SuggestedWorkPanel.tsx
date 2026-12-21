/**
 * The company's "Suggested work": the switch (off until the owner turns it
 * on), the daily limit, what waits, and what became of the last question, so
 * "no ideas" can be told apart from "a spending limit said no".
 *
 * Off with nothing waiting, it is one closed line like the other set-up on the
 * company page; otherwise it stays in view.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Disclosure } from "@/components/Disclosure";
import { ErrorState, Panel, Skeleton, Switch } from "@/components/ui";
import { hasBackend, type CompanyId } from "@/lib/api";
import { isTaskSuggestion, suggestedWorkApi, type SuggestedWork } from "@/lib/api-suggested-work";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { SuggestionCard } from "./SuggestionCard";
import "./suggested-work.css";

/** Under "companies" on purpose: task and company events refresh that prefix. */
export const suggestedWorkKey = (companyId: CompanyId) => [...queryKeys.companies, "suggested-work", companyId] as const;

export function SuggestedWorkPanel({ companyId }: { companyId: CompanyId }) {
  const client = useQueryClient();
  const work = useQuery({ queryKey: suggestedWorkKey(companyId), queryFn: () => suggestedWorkApi.get(companyId), enabled: hasBackend() });
  const save = useMutation({
    mutationFn: (v: { enabled: boolean; limit: number }) => suggestedWorkApi.set(companyId, v.enabled, v.limit),
    onSuccess: (now) => client.setQueryData(suggestedWorkKey(companyId), now),
    onError: (e) => toast("error", t("suggestedWork.saveFailed"), e.message),
  });
  const onSave = (enabled: boolean, limit: number) => save.mutate({ enabled, limit });
  if (work.data && !work.data.enabled && work.data.waiting.length === 0) {
    return (
      <Disclosure title={t("suggestedWork.title")} summary={t("suggestedWork.lede")}>
        <SuggestedWorkView work={work.data} busy={save.isPending} onSave={onSave} lede={false} />
      </Disclosure>
    );
  }
  return (
    <Panel title={t("suggestedWork.title")}>
      {work.error && <ErrorState compact error={work.error} title={t("suggestedWork.loadFailed")} onRetry={() => void work.refetch()} />}
      {work.isPending && <Skeleton lines={2} />}
      {work.data && <SuggestedWorkView work={work.data} busy={save.isPending} onSave={onSave} />}
    </Panel>
  );
}

export interface SuggestedWorkViewProps {
  work: SuggestedWork;
  busy?: boolean;
  onSave: (enabled: boolean, dailyLimit: number) => void;
  /** False where the surrounding section already says what this is. */
  lede?: boolean;
}

export function SuggestedWorkView({ work: w, busy, onSave, lede = true }: SuggestedWorkViewProps) {
  const waiting = w.waiting.filter(isTaskSuggestion);
  const limits = Array.from({ length: w.max_daily_limit }, (_, i) => i + 1);
  return (
    <div className="suggested-work">
      {lede && <p className="muted suggested-work-lede">{t("suggestedWork.lede")}</p>}
      <Switch checked={w.enabled} onChange={(on) => onSave(on, w.daily_limit)} label={t("suggestedWork.switch")} disabled={busy} />
      <p className="faint suggested-work-cost">{t("suggestedWork.cost")}</p>
      {w.enabled && (
        <label className="suggested-work-limit">
          <span>{t("suggestedWork.limit")}</span>
          <select className="select" value={w.daily_limit} onChange={(e) => onSave(true, Number(e.target.value))} disabled={busy}>
            {limits.map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
          <span className="faint">{t("suggestedWork.used", { used: w.used_today, limit: w.daily_limit })}</span>
        </label>
      )}
      {waiting.length > 0 ? (
        <div className="suggested-work-list">
          {waiting.map((p) => (
            <SuggestionCard key={p.id} proposal={p} />
          ))}
        </div>
      ) : (
        w.enabled && <p className="muted">{t("suggestedWork.empty")}</p>
      )}
      {w.enabled && w.last_check && (
        <p className="faint">
          {t(`suggestedWork.last.${w.last_check.outcome}`, { name: w.last_check.employee_name ?? t("suggestedWork.someone"), time: formatRelative(w.last_check.at) })}
          {w.last_check.detail && <span className="suggested-work-detail selectable"> {w.last_check.detail}</span>}
        </p>
      )}
    </div>
  );
}
