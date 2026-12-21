import { useQuery } from "@tanstack/react-query";
import type { TaskView } from "@/lib/api";
import { runStatusApi, runStatusKey, type RunReason } from "@/lib/api-run-status";

/** Pressing Start again changes nothing here: the run's line says what does, and has the button for it. */
const OWNERS_TURN: readonly RunReason[] = ["files_not_allowed", "files_not_allowed_company", "agent_too_old", "agent_files"];

/** The run of a blocked task that waits for something only the owner can put right; otherwise null. */
export function useOwnersTurn(view: TaskView): string | null {
  const last = view.runs.reduce<TaskView["runs"][number] | null>((a, b) => (a && a.updated_at >= b.updated_at ? a : b), null);
  const runId = view.detail.task.status === "blocked" && !view.executing && last ? last.id : null;
  const line = useQuery({ queryKey: runStatusKey({ runId: runId ?? "" }), queryFn: () => runStatusApi.run(runId ?? ""), enabled: runId !== null, staleTime: 0 });
  return runId && line.data && OWNERS_TURN.includes(line.data.reason) ? runId : null;
}
