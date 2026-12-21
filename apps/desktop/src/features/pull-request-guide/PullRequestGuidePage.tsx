/**
 * From "connect GitHub" to the first pull request made by an employee, as one
 * checklist. Every step's state is read from the app (aai-app repos/guide.rs),
 * so it can be left and continued at any time, and a step undone elsewhere is
 * open again. See README.md.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef } from "react";
import { useSearchParams } from "react-router";
import { ErrorState, Page, Skeleton } from "@/components/ui";
import { refreshGithub } from "@/features/github-account/refresh";
import { announce } from "@/lib/announce";
import { pullRequestGuideApi } from "@/lib/api-pull-request-guide";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { GuideView } from "./GuideView";
import { ANOTHER, guideFor } from "./logic";

/** While somebody works, the work may end without a further event. */
const POLL_MS = 5000;

export function PullRequestGuidePage() {
  const t = useT();
  const client = useQueryClient();
  const [params, setParams] = useSearchParams();
  const param = params.get("repo");
  const query = useQuery({
    // Under "tasks", so every task and run event reads it again.
    queryKey: [...queryKeys.tasks, "pull-request-guide", param],
    queryFn: () => pullRequestGuideApi.get(guideFor(param)),
    // Steps are also undone outside the app: look again whenever the page is looked at.
    staleTime: 0,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (q) => (q.state.data?.task?.working ? POLL_MS : false),
  });
  const guide = query.data;

  const follow = useCallback((repo: string | null) => setParams(repo ? { repo } : {}, { replace: true }), [setParams]);
  // Stay with the repository it opened on: once this one has its pull request, "the newest without one" is another.
  const found = guide?.repository ?? null;
  useEffect(() => {
    if (param === null && found) follow(found);
  }, [param, found, follow]);

  const current = guide?.current ?? null;
  const at = guide ? (current ?? "end") : null;
  const before = useRef<string | null>(null);
  useEffect(() => {
    if (at === null || before.current === at) return;
    const first = before.current === null;
    before.current = at;
    if (first) return;
    announce(at === "end" ? t("prGuide.end.title") : t("prGuide.now", { step: t(`prGuide.step.${at}`) }));
    // The button that was pressed went away with its step: go on where the next one is.
    if (!document.activeElement || document.activeElement === document.body) document.getElementById(`guide-${at}`)?.focus();
  }, [at, t]);

  const refresh = useCallback(async () => {
    refreshGithub(client);
    await Promise.all([queryKeys.tasks, queryKeys.extAgents, queryKeys.org].map((queryKey) => client.invalidateQueries({ queryKey })));
  }, [client]);

  return (
    <Page title={t("prGuide.title")} description={t("prGuide.intro")}>
      {query.isPending && <Skeleton lines={8} />}
      {query.error && (
        <ErrorState
          error={query.error}
          compact={guide !== undefined}
          title={t("prGuide.loadFailed")}
          onRetry={() => {
            // The repository in the address may be gone.
            if (param && param !== ANOTHER && !guide) follow(null);
            else void query.refetch();
          }}
        />
      )}
      {guide && <GuideView guide={guide} onRefresh={refresh} onFollow={follow} />}
    </Page>
  );
}
