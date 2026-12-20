import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { failText, LoadProblem } from "@/components/LoadProblem";
import { Button, Panel } from "@/components/ui";
import { spendCheckInApi, type CheckInAnswer, type SpendCheckIn } from "@/lib/api-spend-check-in";
import { BUDGET_KEY, formatUnits } from "@/lib/budget";
import { formatDateTime } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import "./spend-check-in.css";

const waitingQuery = (companyId: string) => ({ queryKey: [...BUDGET_KEY, "check-ins", companyId], queryFn: () => spendCheckInApi.waiting(companyId) });

/** Every question waiting in these companies, for a screen that counts or must not say the same twice. */
export const useSpendCheckIns = (companyIds: readonly string[]): SpendCheckIn[] => useQueries({ queries: companyIds.map(waitingQuery) }).flatMap((q) => q.data ?? []);

/**
 * Tasks that passed the owner's amount and wait for an answer. Renders nothing when no
 * task waits, so it can sit on any screen. Pass `taskId` to show only that task's question
 * (a task page or a chat with the employee working on it).
 */
export function SpendCheckIns({ companyId, taskId }: { companyId: string; taskId?: string }) {
  const client = useQueryClient();
  const waiting = useQuery(waitingQuery(companyId));
  const answer = useMutation({
    mutationFn: ({ task, choice }: { task: string; choice: CheckInAnswer }) => spendCheckInApi.answer(task, choice),
    onSuccess: (reply, { choice }) => {
      if (choice === "keep_paused") toast("success", t("spendCheckIn.staysPaused"));
      else if (reply.resumed) toast("success", t("spendCheckIn.goesOn"));
      else toast("info", t("spendCheckIn.savedNotStarted"), reply.not_resumed ?? undefined);
    },
    onError: (e) => toast("error", t("spendCheckIn.answerFailed"), failText(e)),
    onSettled: () => client.invalidateQueries({ queryKey: BUDGET_KEY }),
  });
  if (waiting.error) return <LoadProblem compact error={waiting.error} title={t("spendCheckIn.loadFailed")} onRetry={() => void waiting.refetch()} />;
  const items = (waiting.data ?? []).filter((c) => !taskId || c.task === taskId);
  if (items.length === 0) return null;
  return (
    <Panel title={t("spendCheckIn.waitingTitle")}>
      <ul className="spend-check-ins">
        {items.map((c) => (
          <li key={c.task}>
            <SpendCheckInCard checkIn={c} busy={answer.isPending && answer.variables.task === c.task} onAnswer={(choice) => answer.mutate({ task: c.task, choice })} />
          </li>
        ))}
      </ul>
    </Panel>
  );
}

/** One question. Both answers stay possible until "keep going"; a kept pause offers only that. */
export function SpendCheckInCard({ checkIn: c, busy, onAnswer }: { checkIn: SpendCheckIn; busy: boolean; onAnswer: (answer: CheckInAnswer) => void }) {
  const known = formatUnits("money", c.spent_micros);
  const spent = c.unpriced_requests > 0 ? t("spendCheckIn.atLeast", { amount: known }) : known;
  const paused = c.answer === "keep_paused";
  return (
    <div className="spend-check-in">
      <div className="cell-stack">
        <strong>{paused ? t("spendCheckIn.pausedAt", { spent }) : t("spendCheckIn.question", { spent })}</strong>
        <Link to={`/tasks/${c.task}`} className="link-btn">
          {c.task_title}
        </Link>
        <span className="muted">{t("spendCheckIn.why", { amount: formatUnits("money", c.amount_micros) })}</span>
        {c.unpriced_requests > 0 && <span className="muted">{plural("spendCheckIn.unknownCost", c.unpriced_requests)}</span>}
        {!paused && <span className="faint">{t("spendCheckIn.since", { time: formatDateTime(c.asked_at) })}</span>}
      </div>
      <div className="row-actions">
        {!paused && (
          <Button disabled={busy} onClick={() => onAnswer("keep_paused")}>
            {t("spendCheckIn.keepPaused")}
          </Button>
        )}
        <Button variant="primary" busy={busy} onClick={() => onAnswer("keep_going")}>
          {t("spendCheckIn.keepGoing")}
        </Button>
      </div>
    </div>
  );
}
