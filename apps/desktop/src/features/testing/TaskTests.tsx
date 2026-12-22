/** The recorded test runs of one task, for its page and for checking its work. Nothing when there are none. */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { List } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Panel } from "@/components/ui";
import { testRunsApi } from "@/lib/api-test-runs";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { TestDialogs, type TestDialog } from "./TestDialogs";
import { TestRunRow, useTestedCode } from "./TestRunRow";
import { NO_TEST_FILTERS, paramsFromFilters, shownForTask, staleProof, testQuery } from "./logic";
import "./testing.css";

const NEWEST = 3;

export function TaskTests({ companyId, taskId }: { companyId: string; taskId: string }) {
  const t = useT();
  const [dialog, setDialog] = useState<TestDialog>(null);
  const filters = { ...NO_TEST_FILTERS, task: taskId };
  const page = useQuery({
    queryKey: [...queryKeys.tasks, "test-runs-of", taskId],
    queryFn: () => testRunsApi.list(testQuery(companyId, filters, null)),
    refetchInterval: (q) => (q.state.data?.runs.some((r) => r.status === "running") ? 2000 : false),
  });
  const all = page.data?.runs ?? [];
  const shown = shownForTask(all, NEWEST);
  const code = useTestedCode(shown);
  if (page.error) return <LoadProblem compact error={page.error} title={t("testRuns.loadFailed")} onRetry={() => void page.refetch()} />;
  if (shown.length === 0) return null;
  return (
    <Panel
      flush
      title={t("testRuns.title")}
      actions={
        all.length > shown.length && (
          <Link to={`/testing?${paramsFromFilters(filters).toString()}`} className="link-btn">
            {t("testRuns.allOfTask")}
          </Link>
        )
      }
    >
      {staleProof(shown, code) && <p className="test-run-stale">{t("testRuns.staleProof")}</p>}
      <List label={t("testRuns.title")}>
        {shown.map((r) => (
          <TestRunRow key={r.id} run={r} code={code.get(r.id)} inTask onOpen={() => setDialog({ look: r.id })} />
        ))}
      </List>
      <TestDialogs companyId={companyId} dialog={dialog} onChange={setDialog} />
    </Panel>
  );
}
