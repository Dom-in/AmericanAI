/** One test run in a list, and the question whether its code changed since. */
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ListRow } from "@/components/ListRow";
import { Badge, Status } from "@/components/ui";
import { testRunsApi, type TestRun, type TestedCode } from "@/lib/api-test-runs";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { aboutCode, inChunks, resultTone } from "./logic";

const NOTHING_KNOWN: ReadonlyMap<string, TestedCode> = new Map();
/** Comparing reads every file of a work folder, so not more often than this. */
const COMPARE_EVERY_MS = 60_000;

/** For each run about code, whether the code is still the same. Empty until known. */
export function useTestedCode(runs: readonly TestRun[]): ReadonlyMap<string, TestedCode> {
  const ids = runs.filter(aboutCode).map((r) => r.id);
  const code = useQuery({
    queryKey: ["test-runs-code", ids],
    queryFn: async () => {
      const parts = await Promise.all(inChunks(ids, 100).map((part) => testRunsApi.code(part)));
      return new Map(parts.flat().map((c) => [c.id, c.code]));
    },
    enabled: ids.length > 0,
    staleTime: COMPARE_EVERY_MS,
    refetchInterval: COMPARE_EVERY_MS,
    placeholderData: keepPreviousData,
  });
  return code.data ?? NOTHING_KNOWN;
}

export function TestRunRow({ run, code, inTask, onOpen }: { run: TestRun; code: TestedCode | undefined; inTask?: boolean; onOpen: () => void }) {
  const t = useT();
  const who = run.source === "action" ? t("testRuns.byYou") : (run.employee_name ?? t("testRuns.formerEmployee"));
  const where = inTask ? null : (run.project_name ?? run.repository_name);
  const old = code === "changed";
  return (
    <ListRow
      className="test-run-row"
      leading={<Status tone={old ? "neutral" : resultTone(run.status)}>{t(`testRuns.status.${run.status}`)}</Status>}
      title={run.command}
      meta={[who, where, inTask ? null : run.task_title].filter(Boolean).join(" · ")}
      dim={old}
      trailing={
        <>
          {run.proof_criterion !== null && <Badge tone={old ? "warn" : "ok"}>{t("testRuns.proof")}</Badge>}
          {old && (
            <Badge tone="warn" title={t("testRuns.outOfDateHelp")}>
              {t("testRuns.outOfDate")}
            </Badge>
          )}
          {run.counts && <span className="muted">{t("testRuns.counts", { ...run.counts })}</span>}
          <span className="muted" title={formatDateTime(run.started_at)}>
            {formatRelative(run.started_at)}
          </span>
        </>
      }
      onSelect={onOpen}
    />
  );
}
