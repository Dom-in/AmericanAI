import { useQueries, type UseQueryResult } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, ScrollText, SlidersHorizontal } from "lucide-react";
import { useMemo, useState } from "react";
import { Button, EmptyState, ErrorState, Field, IconButton, Page, Segmented, Skeleton, Status } from "@/components/ui";
import { api, type OrgView } from "@/lib/api";
import type { AuditEntry } from "@/lib/api-audit";
import { ACTOR_KIND_LABEL, NO_AUDIT_FILTERS, OUTCOME, actionLabel, actorLabel, hiddenFilterCount, shortId, type AuditFilters } from "@/lib/audit";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t as tt } from "@/lib/i18n";
import { useAuditLog, useCompanies, useDeletedCompanies, useSessionState } from "@/lib/queries";
import { IntegrityCard } from "./IntegrityCard";
import "../records/records.css";
import { backendLine } from "@/lib/backendText";

// Employee names only label entries, so they are kept under their own key: "org" is refreshed by
// every org, task and run event, which would refetch every company's org view while this page is open.
// Names are fetched again when the page is opened after a minute.
const namesKey = (companyId: string) => ["audit-names", companyId] as const;
const NAMES_STALE_MS = 60_000;
const toNamePairs = (view: OrgView) => view.employees.map((r) => [r.employee.id, r.employee.name] as const);
// Module-level so `combine` is stable and its result only changes when a query's data does.
const combineNames = (results: UseQueryResult<(readonly [string, string])[]>[]) => new Map(results.flatMap((r) => r.data ?? []));

export function AuditPage() {
  const [filters, setFilters] = useState<AuditFilters>(NO_AUDIT_FILTERS);
  const [expanded, setExpanded] = useState<number | null>(null);
  const [more, setMore] = useState(false);
  const companies = useCompanies();
  const log = useAuditLog(filters);
  const me = useSessionState().data?.user?.id;
  const entries = log.data?.pages.flatMap((p) => p.entries) ?? [];

  // Employee names across companies, so entries say who acted.
  const names = useQueries({
    queries: (companies.data ?? []).map((c) => ({ queryKey: namesKey(c.id), queryFn: () => api.orgView(c.id, true), select: toNamePairs, staleTime: NAMES_STALE_MS })),
    combine: combineNames,
  });
  const deleted = useDeletedCompanies().data;
  const companyName = useMemo(
    () => new Map([...(companies.data ?? []).map((c) => [c.id, c.name] as const), ...(deleted ?? []).map((c) => [c.id, tt("companyDelete.deletedName", { name: c.name })] as const)]),
    [companies.data, deleted],
  );
  const formerName = useMemo(() => new Map((deleted ?? []).flatMap((c) => Object.entries(c.employees))), [deleted]);
  const set = (patch: Partial<AuditFilters>) => setFilters((f) => ({ ...f, ...patch }));
  const clear = () => setFilters(NO_AUDIT_FILTERS);
  const filtered = JSON.stringify(filters) !== JSON.stringify(NO_AUDIT_FILTERS);
  const hidden = hiddenFilterCount(filters);

  return (
    <Page title={tt("audit.title")} description={tt("records.audit.description")}>
      <IntegrityCard />

      <div className="rec-filters">
        <div className="toolbar">
          <Segmented
            label={tt("audit.outcome")}
            value={filters.outcome}
            onChange={(outcome) => set({ outcome })}
            options={[{ value: "" as AuditFilters["outcome"], label: tt("records.all") }, ...(Object.keys(OUTCOME) as (keyof typeof OUTCOME)[]).map((o) => ({ value: o, label: OUTCOME[o].label }))]}
          />
          <span className="toolbar-spacer" />
          {filtered && (
            <Button variant="ghost" onClick={clear}>
              {tt("audit.clearFilters")}
            </Button>
          )}
          <Button icon={SlidersHorizontal} aria-expanded={more} onClick={() => setMore((m) => !m)}>
            {tt("records.filters")}
            {hidden > 0 && <span className="rec-filter-count"> {hidden}</span>}
          </Button>
        </div>
        {more && (
          <div className="rec-filter-panel">
            <div className="rec-filter-fields">
              <Field label={tt("audit.whoActed")}>
                {(p) => (
                  <select className="select" value={filters.actorKind} onChange={(e) => set({ actorKind: e.target.value as AuditFilters["actorKind"], actorId: "" })} {...p}>
                    <option value="">{tt("audit.anyone")}</option>
                    {(Object.keys(ACTOR_KIND_LABEL) as (keyof typeof ACTOR_KIND_LABEL)[]).map((k) => (
                      <option key={k} value={k}>
                        {ACTOR_KIND_LABEL[k]}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
              {filters.actorKind === "employee" && (
                <Field label={tt("audit.employee")}>
                  {(p) => (
                    <select className="select" value={filters.actorId} onChange={(e) => set({ actorId: e.target.value })} {...p}>
                      <option value="">{tt("audit.anyEmployee")}</option>
                      {[...names].map(([id, name]) => (
                        <option key={id} value={id}>
                          {name}
                        </option>
                      ))}
                    </select>
                  )}
                </Field>
              )}
              <Field label={tt("audit.company")}>
                {(p) => (
                  <select className="select" value={filters.companyId} onChange={(e) => set({ companyId: e.target.value })} {...p}>
                    <option value="">{tt("audit.anyCompany")}</option>
                    {[...companyName].map(([id, name]) => (
                      <option key={id} value={id}>
                        {name}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
              <Field label={tt("records.audit.actionCode")} hint={tt("records.audit.actionHint")}>
                {(p) => <input className="input mono" value={filters.action} onChange={(e) => set({ action: e.target.value })} {...p} />}
              </Field>
            </div>
          </div>
        )}
      </div>

      {log.error && <ErrorState error={log.error} title={tt("audit.readFailed")} onRetry={() => void log.refetch()} />}
      {log.isPending ? (
        <Skeleton lines={6} />
      ) : entries.length > 0 ? (
        <div className="rec-table">
          <table aria-label={tt("audit.entries")} className="table">
            <thead>
              <tr>
                <th scope="col">{tt("audit.when")}</th>
                <th scope="col">{tt("audit.who")}</th>
                <th scope="col">{tt("records.audit.what")}</th>
                <th scope="col">{tt("audit.outcome")}</th>
                <th scope="col">{tt("audit.reason")}</th>
                <th scope="col">
                  <span className="sr-only">{tt("audit.details")}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {entries.map((e) => (
                <AuditRow
                  key={e.seq}
                  entry={e}
                  who={e.actor.kind === "human" && me !== undefined && e.actor.id === me ? tt("records.audit.you") : actorLabel(e.actor, (id) => names.get(id) ?? formerName.get(id))}
                  company={e.company_id ? (companyName.get(e.company_id) ?? shortId(e.company_id)) : null}
                  open={expanded === e.seq}
                  onToggle={() => setExpanded((s) => (s === e.seq ? null : e.seq))}
                />
              ))}
            </tbody>
          </table>
        </div>
      ) : log.error ? null : (
        <div className="rec-empty">
          <EmptyState icon={ScrollText} title={filtered ? tt("audit.noMatch") : tt("audit.empty")} actions={filtered ? <Button onClick={clear}>{tt("audit.clearFilters")}</Button> : undefined}>
            <p>{filtered ? tt("audit.noMatchBody") : tt("records.audit.emptyBody")}</p>
          </EmptyState>
        </div>
      )}
      {entries.length > 0 && (
        <div className="rec-foot">
          <span>{tt("audit.nShown", { count: entries.length })}</span>
          {log.hasNextPage && (
            <Button onClick={() => void log.fetchNextPage()} busy={log.isFetchingNextPage}>
              {tt("audit.olderEntries")}
            </Button>
          )}
        </div>
      )}
    </Page>
  );
}

function AuditRow({ entry, who, company, open, onToggle }: { entry: AuditEntry; who: string; company: string | null; open: boolean; onToggle: () => void }) {
  const outcome = OUTCOME[entry.outcome];
  return (
    <>
      <tr>
        <td className="audit-when num" title={formatDateTime(entry.at)}>{formatRelative(entry.at)}</td>
        <td>{who}</td>
        <td title={entry.action}>{actionLabel(entry.action)}</td>
        <td>
          <Status tone={outcome.tone}>{outcome.label}</Status>
        </td>
        <td className="selectable">{entry.reason ? backendLine(entry.reason) : <span className="faint">{tt("records.audit.noReason")}</span>}</td>
        <td>
          <div className="row-actions">
            <IconButton icon={open ? ChevronDown : ChevronRight} label={open ? tt("audit.hideDetails") : tt("audit.showDetails")} aria-expanded={open} onClick={onToggle} />
          </div>
        </td>
      </tr>
      {open && (
        <tr>
          <td colSpan={6}>
            <dl className="dl selectable">
              <dt>{tt("audit.at")}</dt>
              <dd>{formatDateTime(entry.at)}</dd>
              <dt>{tt("records.audit.entry")}</dt>
              <dd className="num">{entry.seq}</dd>
              <dt>{tt("audit.company")}</dt>
              <dd>{company ?? tt("tasks.none")}</dd>
              <dt>{tt("records.audit.actionCode")}</dt>
              <dd className="mono">{entry.action}</dd>
              <dt>{tt("audit.resource")}</dt>
              <dd className="mono">
                {entry.resource_kind}
                {entry.resource_id ? ` ${entry.resource_id}` : ""}
              </dd>
              {entry.risk && (
                <>
                  <dt>{tt("audit.risk")}</dt>
                  <dd>{entry.risk}</dd>
                </>
              )}
              {entry.actor.session_id && (
                <>
                  <dt>{tt("audit.session")}</dt>
                  <dd className="mono">{entry.actor.session_id}</dd>
                </>
              )}
              <dt>{tt("audit.details")}</dt>
              <dd>
                <pre className="code-plain">{JSON.stringify(entry.details, null, 2)}</pre>
              </dd>
              <dt>{tt("audit.hash")}</dt>
              <dd className="mono">{entry.hash}</dd>
            </dl>
          </td>
        </tr>
      )}
    </>
  );
}
