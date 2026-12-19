/** Queries and the pause / resume mutation for scoped pauses. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { pausesApi, type PauseScope } from "@/lib/api-pauses";
import { queryKeys } from "@/lib/events";
import { historyLimit } from "@/lib/pauses";

export const useActivePauses = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.activePauses(companyId ?? ""), queryFn: () => pausesApi.activePauses(companyId as string), enabled: !!companyId });

export const usePausedEmployees = (companyId: string | null) =>
  useQuery({ queryKey: queryKeys.pausedEmployees(companyId ?? ""), queryFn: () => pausesApi.pausedEmployees(companyId as string), enabled: !!companyId });

export function usePauseHistory(companyId: string | null, limit: number) {
  const n = historyLimit(limit);
  return useQuery({ queryKey: queryKeys.pauseHistory(companyId ?? "", n), queryFn: () => pausesApi.history(companyId as string, n), enabled: !!companyId });
}

export type PauseChange = { action: "pause"; scope: PauseScope; reason: string } | { action: "resume"; scope: PauseScope; note: string };

/** Pause or resume one scope; refreshes pauses, the org view and work on success. */
export function usePauseChange() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: PauseChange) => (change.action === "pause" ? pausesApi.pause(change.scope, change.reason.trim()) : pausesApi.resume(change.scope, change.note.trim() || null)),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      void client.invalidateQueries({ queryKey: queryKeys.work });
    },
  });
}
