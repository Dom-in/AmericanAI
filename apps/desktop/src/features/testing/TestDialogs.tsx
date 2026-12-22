/** The two dialogs around test runs: looking at one, and starting one. "Run again" goes from the first to the second. */
import { useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "@/lib/events";
import { RunTestsDialog, type TestPlace } from "./RunTestsDialog";
import { TestRunDialog } from "./TestRunDialog";

export type TestDialog = { look: string } | { start: TestPlace } | null;

export function TestDialogs({ companyId, dialog, onChange }: { companyId: string; dialog: TestDialog; onChange: (next: TestDialog) => void }) {
  const client = useQueryClient();
  if (!dialog) return null;
  const close = () => onChange(null);
  if ("look" in dialog) return <TestRunDialog key={dialog.look} runId={dialog.look} onClose={close} onRunAgain={(run) => onChange({ start: { repositoryId: run.repository_id, taskId: run.task_id } })} />;
  return (
    <RunTestsDialog
      companyId={companyId}
      place={dialog.start}
      onClose={close}
      onStarted={(runId) => {
        void client.invalidateQueries({ queryKey: queryKeys.tasks });
        void client.invalidateQueries({ queryKey: ["repo-actions"] });
        onChange({ look: runId });
      }}
    />
  );
}
