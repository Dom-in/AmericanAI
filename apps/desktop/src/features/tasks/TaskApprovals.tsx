import { useRef } from "react";
import { Link } from "react-router";
import { RiskMark } from "@/components/work";
import { Button, ErrorState, Panel, Skeleton } from "@/components/ui";
import type { ApprovalRequest, Task } from "@/lib/api";
import { PLAN_SUBMIT } from "@/lib/api-plan-first";
import { useApprovalsPending } from "@/lib/queries";
import { t as tt } from "@/lib/i18n";
import { ApprovalCard } from "@/features/reviews/ApprovalCard";

/** Scrolls to and focuses the first held request on the page; false when there is none. */
export function focusHeldRequest(): boolean {
  const card = document.querySelector<HTMLElement>(".task-approvals [data-approval]");
  if (!card) return false;
  card.scrollIntoView({ block: "center", behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  card.focus({ preventScroll: true });
  return true;
}

/**
 * The task's held tool calls, decided right here with the same card as the Reviews inbox
 * (allow once, deny with a reason, or a standing grant where policy allows one). A submitted
 * plan is decided in the plan panel, so it is not repeated here.
 */
export function TaskApprovals({ task, pending }: { task: Task; pending: readonly ApprovalRequest[] }) {
  const views = useApprovalsPending(task.company);
  const section = useRef<HTMLDivElement>(null);
  const held = pending.filter((a) => a.tool !== PLAN_SUBMIT);
  if (held.length === 0) return null;

  const cards = (views.data ?? []).filter((v) => v.request.task_id === task.id && v.request.tool !== PLAN_SUBMIT);
  const shownIds = new Set(cards.map((v) => v.request.id));
  // A request the task knows about but the pending list does not have yet: offer a reload.
  const rest = held.filter((a) => !shownIds.has(a.id));
  const step = (from: HTMLElement, delta: number) => {
    const all = [...(section.current?.querySelectorAll<HTMLElement>("[data-approval]") ?? [])];
    all[all.indexOf(from) + delta]?.focus();
  };

  return (
    <Panel
      title={tt("lib.agentStatus.waiting_for_approval.label")}
      actions={
        <Link to="/reviews" className="link-btn">
          {tt("tasks.openInbox")}
        </Link>
      }
    >
      <div ref={section} className="task-approvals">
        {views.isPending && <Skeleton lines={4} />}
        {views.error && <ErrorState compact error={views.error} title={tt("tasks.approvalsLoadFailed")} onRetry={() => void views.refetch()} />}
        {cards.map((v) => (
          <ApprovalCard key={v.request.id} view={v} onStep={step} />
        ))}
        {!views.isPending && rest.length > 0 && (
          <ul className="fact-list">
            {rest.map((a) => (
              <li key={a.id}>
                <span className="truncate">
                  <span className="mono">{a.tool}</span> <span className="muted selectable">{a.summary}</span>
                </span>
                <span className="row-actions">
                  <RiskMark risk={a.risk} />
                  <Button size="sm" onClick={() => void views.refetch()}>
                    {tt("tasks.reloadApprovals")}
                  </Button>
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Panel>
  );
}
