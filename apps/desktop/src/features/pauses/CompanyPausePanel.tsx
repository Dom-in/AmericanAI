/**
 * Pauses for one company: pause or resume the whole company, any department, and
 * see who is held and why, how long running work has gone without progress
 * (display only), with the history of every pause and resume.
 */
import { useState } from "react";
import { Link } from "react-router";
import { Button, EmptyState, ErrorState, Panel, Skeleton } from "@/components/ui";
import type { Company } from "@/lib/api";
import { formatDateTime } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { activePauseFor, departmentHold, heldBecause, scopeText, splitHistory, type ScopeNames } from "@/lib/pauses";
import { useOrgView } from "@/lib/queries";
import { templateText } from "@/lib/templateText";
import { HeldWorkList } from "./HeldWorkList";
import { PauseButton, PausedBadge } from "./PauseControls";
import { QuietRunsList } from "./QuietRunsList";
import { useActivePauses, usePauseHistory } from "./usePauses";
import "./pauses.css";

const HISTORY_STEP = 20;

export function CompanyPausePanel({ company }: { company: Company }) {
  const t = useT();
  const active = useActivePauses(company.id);
  const org = useOrgView(company.id, false);
  const departments = org.data?.departments ?? [];
  const names: ScopeNames = {
    company: company.name,
    departments: new Map(departments.map((d) => [d.id, templateText(d.name)] as const)),
    employees: new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name] as const)),
  };
  const companyPause = activePauseFor(active.data, { kind: "company", id: company.id });
  const employeePauses = (active.data ?? []).filter((p) => p.scope.kind === "employee");

  return (
    <Panel title={t("pauses.title")} actions={<PauseButton scope={{ kind: "company", id: company.id }} name={company.name} active={companyPause} disabled={!active.data} />}>
      {active.error && <ErrorState error={active.error} title={t("pauses.loadFailed")} onRetry={() => void active.refetch()} />}
      {active.isPending && <Skeleton lines={2} />}
      {active.data && (
        <div className="pause-panel">
          <p className="pause-company">
            {companyPause && <PausedBadge why={heldBecause(companyPause, companyPause.scope, names)} />}
            <span className={companyPause ? "" : "muted"}>{companyPause ? t("pauses.companyPaused", { since: formatDateTime(companyPause.paused_at) }) : t("pauses.companyRunning")}</span>
          </p>

          {departments.length > 0 && (
            <section aria-labelledby={`pause-depts-${company.id}`}>
              <h3 className="pause-subtitle" id={`pause-depts-${company.id}`}>
                {t("pauses.departments")}
              </h3>
              <ul className="pause-list">
                {departments.map((d) => {
                  const own = activePauseFor(active.data, { kind: "department", id: d.id });
                  const hold = departmentHold(active.data, departments, d.id);
                  return (
                    <li key={d.id} className="pause-row">
                      <span className="truncate">{templateText(d.name)}</span>
                      <span className="pause-row-end">
                        {hold && <PausedBadge why={heldBecause(hold, { kind: "department", id: d.id }, names)} />}
                        <PauseButton scope={{ kind: "department", id: d.id }} name={templateText(d.name)} active={own} />
                      </span>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}

          {employeePauses.length > 0 && (
            <section aria-labelledby={`pause-people-${company.id}`}>
              <h3 className="pause-subtitle" id={`pause-people-${company.id}`}>
                {t("pauses.employees")}
              </h3>
              <ul className="pause-list">
                {employeePauses.map((p) => {
                  const name = names.employees?.get(p.scope.id) ?? scopeText(p.scope);
                  return (
                    <li key={p.id} className="pause-row">
                      <Link to={`/employees/${p.scope.id}`} className="truncate">
                        {name}
                      </Link>
                      <span className="pause-row-end">
                        <span className="muted truncate">{p.reason}</span>
                        <PauseButton scope={p.scope} name={name} active={p} />
                      </span>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}

          <HeldWorkList companyId={company.id} />
          <QuietRunsList companyId={company.id} />
          <PauseHistory companyId={company.id} names={names} />
        </div>
      )}
    </Panel>
  );
}

export function PauseHistory({ companyId, names }: { companyId: string; names: ScopeNames }) {
  const t = useT();
  const [limit, setLimit] = useState(HISTORY_STEP);
  const history = usePauseHistory(companyId, limit);
  const records = history.data ?? [];
  const { active, ended } = splitHistory(records);

  return (
    <section aria-labelledby={`pause-history-${companyId}`}>
      <h3 className="pause-subtitle" id={`pause-history-${companyId}`}>
        {t("pauses.history")}
      </h3>
      {history.error && <ErrorState error={history.error} title={t("pauses.historyFailed")} onRetry={() => void history.refetch()} />}
      {history.isPending && <Skeleton lines={2} />}
      {history.data && records.length === 0 && (
        <EmptyState compact title={t("pauses.historyEmpty")}>
          <p>{t("pauses.historyEmptyBody")}</p>
        </EmptyState>
      )}
      {records.length > 0 && (
        <ol className="pause-history">
          {[...active, ...ended].map((r) => (
            <li key={r.id} className="pause-history-item">
              <div className="pause-row">
                <strong className="truncate">{scopeText(r.scope, names)}</strong>
                <span className="pause-row-end faint">{r.resumed_at ? t("pauses.wasPaused", { from: formatDateTime(r.paused_at), to: formatDateTime(r.resumed_at) }) : t("pauses.pausedSince", { since: formatDateTime(r.paused_at) })}</span>
              </div>
              <p className="pause-reason selectable">{r.reason}</p>
              {r.resume_note && <p className="pause-reason muted selectable">{t("pauses.resumeNote", { note: r.resume_note })}</p>}
            </li>
          ))}
        </ol>
      )}
      {records.length >= limit && (
        <Button size="sm" variant="ghost" onClick={() => setLimit((n) => n + HISTORY_STEP)} busy={history.isFetching}>
          {t("pauses.showMore")}
        </Button>
      )}
    </section>
  );
}

/** The "Paused" badge for a company heading, when the whole company is paused. */
export function CompanyPausedMark({ company }: { company: Company }) {
  const active = useActivePauses(company.id);
  const pause = activePauseFor(active.data, { kind: "company", id: company.id });
  return pause ? <PausedBadge why={heldBecause(pause, pause.scope, { company: company.name })} /> : null;
}
