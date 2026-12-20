/**
 * One task an employee suggests, with Add and Dismiss. Self-contained: give it
 * the proposal and it decides it as the signed-in person. "Add" puts an
 * unstarted task in the backlog; nothing here starts work.
 *
 * Props: `proposal`, a staff proposal of type `add_task` (see
 * `isTaskSuggestion`); `onDecided`, optional, called after it was added or
 * dismissed (for a host that keeps its own list, such as a chat);
 * `companyName`, for a host that shows more than one company: the task is
 * added to that company, so its name belongs on the card.
 *
 * Title, description and reason were written by a model: plain text only.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { Button } from "@/components/ui";
import { assistantStaffApi } from "@/lib/api-assistant-staff";
import type { TaskSuggestion } from "@/lib/api-suggested-work";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import "./suggested-work.css";

export interface SuggestionCardProps {
  proposal: TaskSuggestion;
  onDecided?: (added: boolean) => void;
  companyName?: string | null;
}

export function SuggestionCard({ proposal: p, onDecided, companyName }: SuggestionCardProps) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (add: boolean) => (add ? assistantStaffApi.acceptStaffProposal(p.id) : assistantStaffApi.rejectStaffProposal(p.id)),
    onSuccess: (done, add) => {
      if (done.apply_result === "failed") {
        toast("error", t("suggestedWork.addFailed"), done.apply_note ?? "");
        return;
      }
      if (add) toast("success", t("suggestedWork.added"), p.action.title);
      onDecided?.(add);
    },
    onError: (e) => toast("error", t("suggestedWork.decideFailed"), e.message),
    onSettled: () => {
      for (const queryKey of [queryKeys.companies, queryKeys.tasks, queryKeys.work, ["assistant"]]) void client.invalidateQueries({ queryKey });
    },
  });
  const a = p.action;
  return (
    <article className="suggestion" aria-label={a.title}>
      {companyName && <p className="suggestion-company selectable">{companyName}</p>}
      <p className="suggestion-who faint">{t("suggestedWork.byAfter", { name: a.employee_name, task: a.after_task_title })}</p>
      <h4 className="suggestion-title selectable">{a.title}</h4>
      {a.description && <p className="suggestion-text selectable">{a.description}</p>}
      <p className="suggestion-text muted selectable">{t("suggestedWork.why", { reason: p.reason })}</p>
      <div className="suggestion-foot">
        <Button size="sm" variant="primary" icon={Plus} onClick={() => decide.mutate(true)} busy={decide.isPending && decide.variables === true} disabled={decide.isPending}>
          {t("suggestedWork.add")}
        </Button>
        <Button size="sm" variant="ghost" icon={X} onClick={() => decide.mutate(false)} busy={decide.isPending && decide.variables === false} disabled={decide.isPending}>
          {t("suggestedWork.dismiss")}
        </Button>
        <span className="faint suggestion-expires">{t("suggestedWork.expires", { time: formatRelative(p.expires_at) })}</span>
      </div>
    </article>
  );
}
