/** One run: what it printed (live while it runs), how it ended, and using it as proof. */
import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Button, ErrorState, Skeleton } from "@/components/ui";
import { repoActionsApi, type RepoActionRun, type RepoWorkFolder } from "@/lib/api-repo-actions";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { proofChoices, seconds } from "./logic";

export interface RunViewProps {
  run: RepoActionRun;
  folders: readonly RepoWorkFolder[];
  onChanged: () => void;
}

export function RunView({ run: listed, folders, onChanged }: RunViewProps) {
  const t = useT();
  const id = useId();
  const [criterion, setCriterion] = useState(0);
  const [busy, setBusy] = useState(false);
  const read = useQuery({
    // The status is in the key: the final output is read once the list says it ended.
    queryKey: ["repo-action-run", listed.id, listed.status],
    queryFn: () => repoActionsApi.getRun(listed.id),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 1000 : false),
    placeholderData: (previous) => previous,
  });
  if (read.isPending) return <Skeleton lines={3} />;
  if (read.error) return <ErrorState compact error={read.error} title={t("repoActions.runFailed")} onRetry={() => void read.refetch()} />;
  const run = read.data;
  const took = seconds(run);
  const choices = proofChoices(run, folders);
  const proven = listed.proof_criterion ?? run.proof_criterion;

  const prove = async () => {
    setBusy(true);
    try {
      await repoActionsApi.useAsProof(run.id, criterion);
      toast("success", t("repoActions.proofSaved"));
      onChanged();
    } catch (e) {
      toast("error", t("repoActions.proofFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="ra-run-body">
      <p className="faint ra-facts">
        {took !== null && <span>{t("repoActions.took", { seconds: took })}</span>}
        {run.exit_code !== null && <span>{t("repoActions.exitCode", { code: run.exit_code })}</span>}
        {run.head_commit && <span>{t(run.uncommitted ? "repoActions.commitPlus" : "repoActions.commit", { commit: run.head_commit.slice(0, 10) })}</span>}
      </p>
      {run.error && <p className="field-error">{run.error}</p>}
      {run.output_cut && <p className="muted">{t("repoActions.outputCut")}</p>}
      <pre className="ra-output selectable" tabIndex={0} aria-label={t("repoActions.output", { name: run.name })}>
        {run.output || (run.status === "running" ? t("repoActions.noOutputYet") : t("repoActions.noOutput"))}
      </pre>
      {choices && (
        <div className="ra-proof">
          <label htmlFor={id}>{t("repoActions.proofFor")}</label>
          <select id={id} className="select" value={criterion} onChange={(e) => setCriterion(Number(e.currentTarget.value))}>
            {choices.map((c, i) => (
              <option key={i} value={i}>
                {c}
              </option>
            ))}
          </select>
          <Button size="sm" busy={busy} disabled={proven === criterion} onClick={() => void prove()}>
            {proven === criterion ? t("repoActions.proofUsed") : t("repoActions.useAsProof")}
          </Button>
        </div>
      )}
    </div>
  );
}
