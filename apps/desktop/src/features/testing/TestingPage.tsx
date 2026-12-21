import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { FlaskConical, Play } from "lucide-react";
import { useCallback, useState } from "react";
import { useSearchParams } from "react-router";
import { List } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Page, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { testRunsApi } from "@/lib/api-test-runs";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { useProjects } from "@/lib/queries";
import { TestDialogs, type TestDialog } from "./TestDialogs";
import { TestRunRow, useTestedCode } from "./TestRunRow";
import { NO_TEST_FILTERS, RESULTS, filtersFromParams, isFiltered, paramsFromFilters, testQuery, type TestFilters } from "./logic";
import "./testing.css";

/** Every test run of a company, newest first, with its recorded result. */
export function TestingPage() {
  const t = useT();
  return (
    <Page wide title={t("testRuns.title")} description={t("testRuns.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <TestRuns key={companyId} companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function TestRuns({ companyId }: { companyId: string }) {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const filters = filtersFromParams(params);
  const setFilters = useCallback((patch: Partial<TestFilters>) => setParams((now) => paramsFromFilters({ ...filtersFromParams(now), ...patch }), { replace: true }), [setParams]);
  const [dialog, setDialog] = useState<TestDialog>(null);
  const projects = useProjects(companyId).data ?? [];

  // Under "tasks": refreshed when work on a task moves on.
  const pages = useInfiniteQuery({
    queryKey: [...queryKeys.tasks, "test-runs", companyId, filters],
    queryFn: ({ pageParam }) => testRunsApi.list(testQuery(companyId, filters, pageParam)),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
    refetchInterval: (q) => (q.state.data?.pages.some((p) => p.runs.some((r) => r.status === "running")) ? 2000 : 15_000),
    placeholderData: keepPreviousData,
  });
  const runs = pages.data?.pages.flatMap((p) => p.runs) ?? [];
  const code = useTestedCode(runs);
  const filtered = isFiltered(filters);
  const taskTitle = filters.task ? runs.find((r) => r.task_id === filters.task)?.task_title : null;
  const showAll = (
    <Button size="sm" variant="ghost" onClick={() => setFilters(NO_TEST_FILTERS)}>
      {t("testRuns.showAll")}
    </Button>
  );
  const runTests = (
    <Button variant="primary" icon={Play} onClick={() => setDialog({ start: { repositoryId: null, taskId: null } })}>
      {t("testRuns.runTests")}
    </Button>
  );

  return (
    <section className="panel">
      {(runs.length > 0 || filtered) && (
        <header className="panel-head">
          <div className="toolbar">
            {projects.length > 0 && (
              <select className="select" aria-label={t("testRuns.project")} value={filters.project} onChange={(e) => setFilters({ project: e.target.value })}>
                <option value="">{t("testRuns.anyProject")}</option>
                {projects.map(({ project }) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))}
              </select>
            )}
            <select className="select" aria-label={t("testRuns.result")} value={filters.result} onChange={(e) => setFilters({ result: e.target.value as TestFilters["result"] })}>
              <option value="">{t("testRuns.anyResult")}</option>
              {RESULTS.map((r) => (
                <option key={r} value={r}>
                  {t(`testRuns.result.${r}`)}
                </option>
              ))}
            </select>
            {filters.task && <Badge tone="accent">{taskTitle ? t("testRuns.forTask", { task: taskTitle }) : t("testRuns.forOneTask")}</Badge>}
            {filtered && showAll}
          </div>
          <div className="panel-actions">{runTests}</div>
        </header>
      )}
      <div className="panel-body panel-body-flush">
        {pages.error ? (
          <LoadProblem error={pages.error} title={t("testRuns.loadFailed")} onRetry={() => void pages.refetch()} />
        ) : pages.isPending ? (
          <Skeleton lines={6} />
        ) : runs.length === 0 && filtered ? (
          <EmptyState compact icon={FlaskConical} title={t("testRuns.noMatch")} actions={showAll} />
        ) : runs.length === 0 ? (
          <EmptyState icon={FlaskConical} title={t("testRuns.empty")} actions={runTests}>
            <p>{t("testRuns.emptyBody")}</p>
          </EmptyState>
        ) : (
          <List label={t("testRuns.title")}>
            {runs.map((r) => (
              <TestRunRow key={r.id} run={r} code={code.get(r.id)} onOpen={() => setDialog({ look: r.id })} />
            ))}
          </List>
        )}
      </div>
      {!pages.error && !pages.isPending && (
        <footer className="table-foot test-runs-foot">
          <span className="muted">{t("testRuns.notListed")}</span>
          {pages.hasNextPage && (
            <Button size="sm" onClick={() => void pages.fetchNextPage()} busy={pages.isFetchingNextPage}>
              {t("testRuns.older")}
            </Button>
          )}
        </footer>
      )}
      <TestDialogs companyId={companyId} dialog={dialog} onChange={setDialog} />
    </section>
  );
}
