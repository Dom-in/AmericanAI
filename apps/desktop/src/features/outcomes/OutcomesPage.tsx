import { useQuery } from "@tanstack/react-query";
import { Plus, Target } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, EmptyState, Page, Section, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { outcomesApi, type OutcomeView } from "@/lib/api-outcomes";
import { useT } from "@/lib/i18n";
import { outcomesKey } from "@/lib/outcomes";
import { NewOutcomeDialog } from "./NewOutcomeDialog";
import { OutcomeCard } from "./OutcomeCard";
import "./outcomes.css";

/** Spending moves without a task event, so a running job is read again this often. */
const REFRESH_MS = 15_000;

/** "Own this result": give one employee a result, and see what is proven so far. */
export function OutcomesPage() {
  const t = useT();
  return (
    <Page title={t("outcomes.title")} description={t("outcomes.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <Outcomes key={companyId} companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function Outcomes({ companyId }: { companyId: string }) {
  const t = useT();
  const [creating, setCreating] = useState(false);
  const jobs = useQuery({
    queryKey: outcomesKey(companyId),
    queryFn: () => outcomesApi.list(companyId),
    refetchInterval: (q) => (q.state.data?.some((j) => j.status === "active") ? REFRESH_MS : false),
  });
  const all = jobs.data ?? [];
  const ended = (j: OutcomeView) => j.status === "done" || j.status === "stopped";
  const open = all.filter((j) => !ended(j));
  const past = all.filter(ended);
  const add = (
    <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
      {t("outcomes.new")}
    </Button>
  );
  return (
    <>
      {jobs.error && <LoadProblem error={jobs.error} title={t("outcomes.loadFailed")} onRetry={() => void jobs.refetch()} />}
      {jobs.isPending && <Skeleton lines={4} />}
      {jobs.data && all.length === 0 && (
        <EmptyState icon={Target} title={t("outcomes.emptyTitle")} actions={add}>
          <p>{t("outcomes.emptyBody")}</p>
        </EmptyState>
      )}
      {all.length > 0 && (
        <Section title={t("outcomes.open")} count={open.length} actions={add}>
          {open.length === 0 ? (
            <p className="muted">{t("outcomes.noneOpen")}</p>
          ) : (
            <ul className="outcome-list">
              {open.map((job) => (
                <OutcomeCard key={job.id} job={job} />
              ))}
            </ul>
          )}
        </Section>
      )}
      {past.length > 0 && (
        <Section title={t("outcomes.ended")} count={past.length}>
          <ul className="outcome-list">
            {past.map((job) => (
              <OutcomeCard key={job.id} job={job} />
            ))}
          </ul>
        </Section>
      )}
      {creating && <NewOutcomeDialog companyId={companyId} onClose={() => setCreating(false)} />}
    </>
  );
}
