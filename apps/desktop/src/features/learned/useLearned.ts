import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { learnedApi, type LearnedDecision, type LearnedItem } from "@/lib/api-learned";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

export const useCompanyLearning = (companyId: string) => useQuery({ queryKey: queryKeys.companyLearning(companyId), queryFn: () => learnedApi.company(companyId) });

export const useTaskLearned = (taskId: string) => useQuery({ queryKey: queryKeys.taskLearned(taskId), queryFn: () => learnedApi.task(taskId) });

/** Keep, change, forget or undo; every screen that shows lessons is refreshed. */
export function useDecide(item: LearnedItem, onDone?: () => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (d: LearnedDecision) => learnedApi.decide(item.id, d),
    onSuccess: (_r, d) => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", t(d.decision === "keep" && item.kind === "advice" ? "learned.done.advice" : `learned.done.${d.decision}`));
      onDone?.();
    },
    onError: (err) => toast("error", t("learned.decideFailed"), err.message),
  });
}
