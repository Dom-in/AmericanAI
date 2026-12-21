import { Button } from "@/components/ui";
import { bridgeApi, type PairedComputer, type WorkSetup } from "@/lib/api-bridge";
import { formatUsd, formatClock } from "@/lib/format";
import { useT } from "@/lib/i18n";
import type { BridgeAction } from "./useBridge";

/** How long the owner can let tasks start without a question. */
const HOURS = [1, 4, 8] as const;

/** What the owner of this PC allowed the main one, and how tasks start. */
export function WorkTerms({ c, work: w, action, stopped, onEdit }: { c: PairedComputer; work: WorkSetup; action: BridgeAction; stopped: boolean; onEdit: () => void }) {
  const t = useT();
  const until = w.without_asking_until;
  return (
    <div className="bridge-terms">
      {w.folder && <p>{t(w.change_files ? "bridge.work.mayChange" : "bridge.work.mayRead", { folder: w.folder })}</p>}
      <p>{w.paid && w.monthly_limit_usd !== null ? t("bridge.work.withPaid", { model: w.model_id, limit: formatUsd(w.monthly_limit_usd) }) : t("bridge.work.with", { model: w.model_id })}</p>
      <p>{until ? t("bridge.work.noAsking", { time: formatClock(until) }) : t("bridge.work.asks")}</p>
      <div className="toolbar">
        {until ? (
          <Button size="sm" busy={action.busy} onClick={() => action.run(() => bridgeApi.workWithoutAsking(c.id, 0))}>
            {t("bridge.work.askAgain")}
          </Button>
        ) : (
          HOURS.map((h) => (
            <Button key={h} size="sm" disabled={action.busy || stopped} onClick={() => action.run(() => bridgeApi.workWithoutAsking(c.id, h))}>
              {t("bridge.work.forHours", { count: h })}
            </Button>
          ))
        )}
        <Button size="sm" disabled={action.busy || stopped} onClick={onEdit}>
          {t("bridge.work.change")}
        </Button>
      </div>
    </div>
  );
}
