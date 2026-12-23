/**
 * On the employee's page, under the agent app they work through: what happens when that app
 * reports its usage limit. Wait for the reset (the default), or let the owner's backups carry
 * the task on until then, in the order the owner chose.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Plus, X } from "lucide-react";
import { useState } from "react";
import { Button, ErrorState, IconButton, Segmented, Skeleton, Status } from "@/components/ui";
import { Disclosure } from "@/components/Disclosure";
import { hasBackend } from "@/lib/api";
import { extAgentsApi, type AtLimit, type Backup, type BackupView, type LimitPlanView } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { addable, backupKey, backupName, costText, lockedWhy, MAX_BACKUPS, moved, planAgentName, planOf, refused, unusableText, withAdded, without } from "./logic";
import "./limit-backup.css";

function Row({ view, agentName, index, count, why, onMove, onRemove }: { view: BackupView; agentName: string; index: number; count: number; why: string | null; onMove: (by: -1 | 1) => void; onRemove: () => void }) {
  const t = useT();
  const problem = unusableText(view, agentName);
  const name = backupName(view);
  return (
    <li className="limit-backup-row">
      <div className="limit-backup-what">
        <span className="limit-backup-name">
          <span className="limit-backup-order num">{index + 1}.</span>
          <strong>{name}</strong>
        </span>
        <span className="limit-backup-note">{costText(view.cost)}</span>
        {problem && <span className="limit-backup-note limit-backup-problem">{problem}</span>}
      </div>
      {!why && (
        <div className="limit-backup-actions">
          <IconButton icon={ArrowUp} label={t("limitBackup.up", { name })} disabled={index === 0} onClick={() => onMove(-1)} />
          <IconButton icon={ArrowDown} label={t("limitBackup.down", { name })} disabled={index === count - 1} onClick={() => onMove(1)} />
          <IconButton icon={X} label={t("limitBackup.remove", { name })} onClick={onRemove} />
        </div>
      )}
    </li>
  );
}

function Plan({ employeeId, view }: { employeeId: string; view: LimitPlanView }) {
  const t = useT();
  const client = useQueryClient();
  const [adding, setAdding] = useState("");
  const key = [...queryKeys.extAgents, "limit-plan", employeeId];
  const save = useMutation({
    mutationFn: (plan: { at_limit: AtLimit; backups: Backup[] }) => extAgentsApi.setLimitPlan(employeeId, plan),
    onSuccess: (next) => client.setQueryData(key, next),
    onError: (e: Error) => toast("error", t("limitBackup.saveFailed"), e.message),
  });
  const why = lockedWhy(view) ?? (save.isPending ? t("limitBackup.saving") : null);
  const agentName = planAgentName(view);
  const plan = planOf(view);
  const offer = addable(view.choices, plan.backups);
  const never = refused(view.choices);
  const chosen = offer.find((c) => backupKey(c.backup) === adding) ?? offer[0];
  const full = plan.backups.length >= MAX_BACKUPS;
  const handingOver = view.at_limit === "hand_over";
  return (
    <div className="limit-backup">
      <Segmented<AtLimit>
        label={t("limitBackup.choice", { app: agentName })}
        value={view.at_limit}
        options={[
          { value: "wait", label: t("limitBackup.wait") },
          { value: "hand_over", label: t("limitBackup.handOver") },
        ]}
        onChange={(at_limit) => {
          if (!why && at_limit !== view.at_limit) save.mutate({ ...plan, at_limit });
        }}
      />
      {why && <p className="limit-backup-note">{why}</p>}
      <p className="limit-backup-note">{t(handingOver ? "limitBackup.handOverHint" : "limitBackup.waitHint", { app: agentName })}</p>
      {handingOver && (
        <>
          {view.backups.length === 0 ? (
            <p className="limit-backup-note">{t("limitBackup.none")}</p>
          ) : (
            <ol className="limit-backup-list">
              {view.backups.map((b, i) => (
                <Row
                  key={backupKey(b.backup)}
                  view={b}
                  agentName={agentName}
                  index={i}
                  count={view.backups.length}
                  why={why}
                  onMove={(by) => save.mutate({ ...plan, backups: moved(plan.backups, i, by) })}
                  onRemove={() => save.mutate({ ...plan, backups: without(plan.backups, i) })}
                />
              ))}
            </ol>
          )}
          {!why && offer.length > 0 && (
            <div className="limit-backup-add">
              <select className="select" value={chosen ? backupKey(chosen.backup) : ""} onChange={(e) => setAdding(e.target.value)} aria-label={t("limitBackup.addLabel")}>
                {offer.map((c) => (
                  <option key={backupKey(c.backup)} value={backupKey(c.backup)}>
                    {`${backupName(c)} · ${costText(c.cost)}`}
                  </option>
                ))}
              </select>
              <Button size="sm" icon={Plus} why={full ? t("limitBackup.full", { count: MAX_BACKUPS }) : !chosen ? t("limitBackup.nothingToAdd") : null} onClick={() => chosen && save.mutate({ ...plan, backups: withAdded(plan.backups, chosen.backup) })}>
                {t("limitBackup.add")}
              </Button>
            </div>
          )}
          {never.length > 0 && (
            <div className="limit-backup-never">
              <p className="limit-backup-note">{t("limitBackup.never", { app: agentName })}</p>
              <ul className="limit-backup-chips">
                {never.map((c) => (
                  <li key={backupKey(c.backup)}>
                    <Status tone="neutral">{`${backupName(c)}: ${unusableText(c, agentName) ?? ""}`}</Status>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </>
      )}
    </div>
  );
}

/** Shown only for someone who works through an agent app. */
export function LimitBackup({ employeeId }: { employeeId: string }) {
  const t = useT();
  const plan = useQuery({ queryKey: [...queryKeys.extAgents, "limit-plan", employeeId], queryFn: () => extAgentsApi.limitPlan(employeeId), enabled: hasBackend() });
  if (plan.isPending && plan.fetchStatus === "idle") return null;
  if (plan.data && !plan.data.agent) return null;
  return (
    <Disclosure title={t("limitBackup.title")} summary={plan.data ? t(plan.data.at_limit === "hand_over" ? "limitBackup.summaryHandOver" : "limitBackup.summaryWait", { app: planAgentName(plan.data) }) : undefined}>
      {plan.isPending ? <Skeleton lines={2} /> : plan.isError ? <ErrorState error={plan.error} compact onRetry={() => void plan.refetch()} /> : <Plan employeeId={employeeId} view={plan.data} />}
    </Disclosure>
  );
}
