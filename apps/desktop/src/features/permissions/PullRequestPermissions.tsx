/** Repositories where the owner lets AmericanAI open pull requests by itself: a lasting permission, taken back here. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { GitPullRequest } from "lucide-react";
import { List, ListRow } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, ErrorState, Panel } from "@/components/ui";
import { repositoriesApi } from "@/lib/api-repositories";
import { formatRelative } from "@/lib/format";
import { GRANTS_KEY } from "@/lib/grants";
import { t } from "@/lib/i18n";

export function PullRequestPermissions() {
  const client = useQueryClient();
  // Under GRANTS_KEY: forbidding lasting permissions takes these back too.
  const choices = useQuery({ queryKey: [...GRANTS_KEY, "pull-requests"], queryFn: repositoriesApi.finishChoices });
  const takeBack = useMutation({
    mutationFn: (repositoryId: string) => repositoriesApi.setFinishChoice(repositoryId, false),
    onSettled: () => void client.invalidateQueries({ queryKey: GRANTS_KEY }),
  });
  const on = (choices.data ?? []).filter((c) => c.opens_itself);
  if (choices.error) return <LoadProblem compact error={choices.error} title={t("permissions.loadFailed")} onRetry={() => void choices.refetch()} />;
  if (on.length === 0) return null;
  return (
    <Panel title={t("pullRequests.permission.title")} flush>
      {takeBack.error && <ErrorState compact error={takeBack.error} title={t("pullRequests.choice.saveFailed")} />}
      <List label={t("pullRequests.permission.title")}>
        {on.map((c) => (
          <ListRow
            key={c.repository_id}
            leading={<GitPullRequest size={18} aria-hidden />}
            title={<strong>{c.repository}</strong>}
            meta={
              <>
                {t("pullRequests.permission.body", { branch: c.work_branch })}
                {c.chosen_at && ` · ${formatRelative(c.chosen_at)}`}
              </>
            }
            actions={
              <Button size="sm" variant="danger-quiet" busy={takeBack.isPending && takeBack.variables === c.repository_id} disabled={takeBack.isPending} onClick={() => takeBack.mutate(c.repository_id)}>
                {t("permissions.revoke")}
              </Button>
            }
          />
        ))}
      </List>
    </Panel>
  );
}
