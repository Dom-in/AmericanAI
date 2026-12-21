import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Monitor } from "lucide-react";
import { Button, ErrorState } from "@/components/ui";
import { hasBackend, type Task } from "@/lib/api";
import { bridgeApi, type HandOver, type PairedComputer } from "@/lib/api-bridge";
import { deviceWhy } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { isAway, takers } from "./logic";
import { PassphraseDialog } from "./PassphraseDialog";
import { BRIDGE_KEY, useBridgeAction, useBridgeStatus, type BridgeAction } from "./useBridge";
import "./bridge.css";

const POLL_MS = 3000;

/** On a task: which linked PC could do it, or how far the one that has it is. Nothing without a linked PC. */
export function useHandOver(task: Task) {
  const status = useBridgeStatus();
  const last = useQuery({ queryKey: [...BRIDGE_KEY, "task", task.id, task.status], queryFn: () => bridgeApi.handOverOf(task.id), enabled: hasBackend(), refetchInterval: (q) => (isAway(q.state.data) ? POLL_MS : false) });
  return { last: last.data ?? null, away: isAway(last.data), computers: status.data ? takers(status.data, task) : [] };
}

export function HandOverPanel({ task, last, computers }: { task: Task; last: HandOver | null; computers: PairedComputer[] }) {
  const client = useQueryClient();
  const action = useBridgeAction();
  const run = (what: () => Promise<unknown>) =>
    action.run(async () => {
      try {
        await what();
      } finally {
        void client.invalidateQueries({ queryKey: queryKeys.tasks });
      }
    });
  return (
    <>
      <HandOverView task={task} last={last} computers={computers} action={{ ...action, run }} />
      <PassphraseDialog action={action} />
    </>
  );
}

/** Pure, so each stage can be rendered without a backend. */
export function HandOverView({ task, last, computers, action }: { task: Pick<Task, "id" | "status">; last: HandOver | null; computers: PairedComputer[]; action: BridgeAction }) {
  const t = useT();
  const away = isAway(last);
  const cameBack = last?.stage === "returned" && task.status === "assigned";
  if (!away && !cameBack && computers.length === 0 && !action.error) return null;
  return (
    <section className="bridge-hand" aria-label={t("bridge.hand.title")}>
      <Monitor size={18} aria-hidden />
      <div>
        {last && away && <p role="status">{t(`bridge.hand.${last.stage}`, { name: last.device_name })}</p>}
        {last && cameBack && <p>{t("bridge.hand.returned", { name: last.device_name, why: deviceWhy(last.detail ?? "") })}</p>}
        {!away && computers.length > 0 && <p className="muted">{t("bridge.hand.what")}</p>}
        {action.error && <ErrorState compact error={action.error} title={t("bridge.notChanged")} />}
      </div>
      {away ? (
        <Button variant="danger-quiet" busy={action.busy} onClick={() => action.run(() => bridgeApi.takeBack(task.id))}>
          {t("bridge.hand.takeBack")}
        </Button>
      ) : (
        computers.map((c) => (
          <Button key={c.id} busy={action.busy} onClick={() => action.run(() => bridgeApi.handOver(task.id, c.id))}>
            {t("bridge.hand.give", { name: c.name })}
          </Button>
        ))
      )}
    </section>
  );
}
