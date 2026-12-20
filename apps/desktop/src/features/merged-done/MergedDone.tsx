import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Link } from "react-router";
import { Button, ErrorState, Panel, Status, Switch } from "@/components/ui";
import type { CompanyId, ProjectId, Task, TaskId } from "@/lib/api";
import { mergedDoneApi, mergedDoneKeys, type TaskPullRequest } from "@/lib/api-merged-done";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { PR_STATE_KEY, PR_TONE, mergeMessage, safePrUrl } from "./logic";

/** The task's pull requests and whether it waits for a merge. Renders nothing for a task without one. */
export function MergeStatusCard({ taskId }: { taskId: TaskId }) {
  const client = useQueryClient();
  const status = useQuery({ queryKey: mergedDoneKeys.status(taskId), queryFn: () => mergedDoneApi.status(taskId) });
  const check = useMutation({
    mutationFn: () => mergedDoneApi.check(taskId),
    // The check may have completed the task.
    onSettled: () => void client.invalidateQueries({ queryKey: ["tasks"] }),
  });
  if (status.error) return <ErrorState compact error={status.error} title={t("mergedDone.loadFailed")} onRetry={() => void status.refetch()} />;
  if (!status.data || status.data.pull_requests.length === 0) return null;
  const message = mergeMessage(status.data);
  return (
    <Panel
      title={t("mergedDone.cardTitle")}
      actions={
        status.data.blocking > 0 && (
          <Button size="sm" icon={RefreshCw} busy={check.isPending} onClick={() => check.mutate()}>
            {t("mergedDone.checkNow")}
          </Button>
        )
      }
    >
      {message && <p>{t(message)}</p>}
      {check.error && <ErrorState compact error={check.error} title={t("mergedDone.loadFailed")} />}
      <ul className="plain-list">
        {status.data.pull_requests.map((pr) => (
          <PullRequestRow key={pr.trace_id} pr={pr} />
        ))}
      </ul>
    </Panel>
  );
}

function PullRequestRow({ pr }: { pr: TaskPullRequest }) {
  const url = safePrUrl(pr);
  return (
    <li className="cell-stack">
      <span>
        <Status tone={PR_TONE[pr.state]}>{t(PR_STATE_KEY[pr.state])}</Status>{" "}
        <span className="selectable">
          {pr.repository} #{pr.number}
        </span>{" "}
        {url && (
          <a href={url} title={url} target="_blank" rel="noreferrer noopener">
            {t("mergedDone.openLink")}
          </a>
        )}
      </span>
      {pr.state !== "merged" && <span className="faint">{pr.last_checked_at ? t("mergedDone.lastChecked", { when: formatRelative(pr.last_checked_at) }) : t("mergedDone.neverChecked")}</span>}
      {pr.state !== "merged" && pr.last_error && <span className="tone-warn selectable">{t("mergedDone.checkFailed", { error: pr.last_error })}</span>}
    </li>
  );
}

/** Accepted work that only waits for a merge. Renders nothing when there is none. */
export function MergeWaitList({ companyId = null }: { companyId?: CompanyId | null }) {
  const waits = useQuery({ queryKey: mergedDoneKeys.waits(companyId), queryFn: () => mergedDoneApi.waits(companyId) });
  if (waits.error) return <ErrorState compact error={waits.error} title={t("mergedDone.loadFailed")} onRetry={() => void waits.refetch()} />;
  if (!waits.data || waits.data.length === 0) return null;
  return (
    <Panel title={t("mergedDone.listTitle")}>
      <p className="muted">{t("mergedDone.listLede")}</p>
      <ul className="plain-list">
        {waits.data.map((w) => (
          <li key={w.task_id} className="cell-stack">
            <Link to={`/tasks/${w.task_id}`} className="strong-link">
              {w.title}
            </Link>
            <span className="faint">{t("mergedDone.readySince", { when: formatRelative(w.since) })}</span>
            <ul className="plain-list">
              {w.pull_requests.map((pr) => (
                <PullRequestRow key={pr.trace_id} pr={pr} />
              ))}
            </ul>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

/** The owner's switch for one project. */
export function MergeRuleSwitch({ projectId }: { projectId: ProjectId }) {
  const client = useQueryClient();
  const rule = useQuery({ queryKey: mergedDoneKeys.rule(projectId), queryFn: () => mergedDoneApi.rule(projectId) });
  const set = useMutation({
    mutationFn: (required: boolean) => mergedDoneApi.setRule(projectId, required),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["tasks"] }),
  });
  if (rule.error) return <ErrorState compact error={rule.error} title={t("mergedDone.loadFailed")} onRetry={() => void rule.refetch()} />;
  if (!rule.data) return null;
  return (
    <div className="cell-stack">
      <Switch checked={rule.data.required} disabled={set.isPending} onChange={(v) => set.mutate(v)} label={t("mergedDone.ruleLabel")} />
      <span className="faint">{rule.data.required ? t("mergedDone.ruleOn") : t("mergedDone.ruleOff")}</span>
      {set.error && <ErrorState compact error={set.error} title={t("mergedDone.ruleFailed")} />}
    </div>
  );
}

/** What to say after the owner accepted work: it may still wait for the merge. */
export function acceptedMessage(task: Task, completed: string): string {
  return task.status === "completed" ? completed : t("mergedDone.acceptedToast");
}
