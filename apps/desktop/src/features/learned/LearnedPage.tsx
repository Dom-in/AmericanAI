import { GraduationCap } from "lucide-react";
import { Link } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import type { FailureItem, LearnedItem, RepeatedWork } from "@/lib/api-learned";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { failureTool, groupLearned, reasonText } from "@/lib/learned";
import { LearnedCard } from "./LearnedCard";
import { useCompanyLearning } from "./useLearned";
import "./learned.css";

/**
 * What a company's employees learned from their work, whether it helped, and the owner's say
 * in it. The counts come from recorded tasks; the app never says more than they show.
 */
export function LearnedPage() {
  return (
    <Page title={t("learned.title")} description={t("learned.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <Learned key={companyId} companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function Learned({ companyId }: { companyId: string }) {
  const learning = useCompanyLearning(companyId);
  if (learning.error) return <ErrorState error={learning.error} title={t("learned.loadFailed")} onRetry={() => void learning.refetch()} />;
  if (!learning.data) {
    return (
      <div className="panel">
        <Skeleton lines={4} />
      </div>
    );
  }
  const { items, failures, repeated, switched_off } = learning.data;
  const { todo, inUse, out } = groupLearned(items);
  return (
    <div className="learned">
      {switched_off.length > 0 && <p className="muted">{t("learned.switchedOff", { names: switched_off.join(", ") })}</p>}
      {(todo.length > 0 || repeated.length > 0) && (
        <Panel title={t("learned.todo")} flush>
          <ul className="learned-list">
            {repeated.map((r) => (
              <Repeated key={r.proposal_id} work={r} />
            ))}
            {todo.map((i) => (
              <LearnedCard key={i.id} item={i} />
            ))}
          </ul>
        </Panel>
      )}
      <Panel title={t("learned.inUse")} flush>
        {inUse.length > 0 ? (
          <Cards items={inUse} />
        ) : (
          <EmptyState
            icon={GraduationCap}
            compact
            title={t("learned.emptyTitle")}
            actions={
              <Link className="btn btn-secondary" to="/tasks">
                {t("learned.openTasks")}
              </Link>
            }
          >
            <p>{t("learned.emptyBody")}</p>
          </EmptyState>
        )}
      </Panel>
      {out.length > 0 && (
        <Disclosure title={t("learned.out", { count: out.length })} summary={t("learned.outSummary")}>
          <Cards items={out} />
        </Disclosure>
      )}
      {failures.length > 0 && (
        <Disclosure title={t("learned.wentWrong", { count: failures.length })} summary={t("learned.wentWrongSummary")}>
          <ul className="fact-list">
            {failures.map((f) => (
              <Failure key={f.id} failure={f} />
            ))}
          </ul>
        </Disclosure>
      )}
    </div>
  );
}

function Cards({ items }: { items: LearnedItem[] }) {
  return (
    <ul className="learned-list">
      {items.map((i) => (
        <LearnedCard key={i.id} item={i} />
      ))}
    </ul>
  );
}

/** Repeated work the owner can turn into a skill. Deciding happens where every drafted skill is decided on. */
export function Repeated({ work: r }: { work: RepeatedWork }) {
  return (
    <li className="learned-card">
      <p className="learned-text">{t("learned.repeated", { count: r.times })}</p>
      <p className="learned-meta">
        {`${t("learned.latest")} `}
        <Link to={`/tasks/${r.task_id}`}>{r.task_title}</Link>
      </p>
      <div className="learned-actions">
        <Link className="btn btn-secondary btn-sm" to="/skills">
          {t("learned.openSkill")}
        </Link>
      </div>
    </li>
  );
}

function Failure({ failure: f }: { failure: FailureItem }) {
  return (
    <li>
      <span>
        <Link to={`/tasks/${f.task_id}`}>{f.task_title}</Link>
        <br />
        <span className="faint">
          {f.employee_name} · {reasonText(f.rule, failureTool(f))}
        </span>
      </span>
      <span className="faint">{formatRelative(f.at)}</span>
    </li>
  );
}
