import { useMutation, useQueries, useQueryClient, type UseQueryResult } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, ScrollText, ShieldAlert, ShieldCheck } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { api, type OrgView } from "@/lib/api";
import { auditApi, type AuditEntry, type AuditIntegrity } from "@/lib/api-audit";
import { ACTOR_KIND_LABEL, NO_AUDIT_FILTERS, OUTCOME, actorLabel, describeAnchor, shortId, type AuditFilters } from "@/lib/audit";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAuditIntegrity, useAuditLog, useCompanies } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";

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
  const companies = useCompanies();
  const log = useAuditLog(filters);
  const entries = log.data?.pages.flatMap((p) => p.entries) ?? [];

  // Employee names across companies, so entries say who acted.
  const names = useQueries({
    queries: (companies.data ?? []).map((c) => ({ queryKey: namesKey(c.id), queryFn: () => api.orgView(c.id, true), select: toNamePairs, staleTime: NAMES_STALE_MS })),
    combine: combineNames,
  });
  const companyName = useMemo(() => new Map((companies.data ?? []).map((c) => [c.id, c.name])), [companies.data]);
  const set = (patch: Partial<AuditFilters>) => setFilters((f) => ({ ...f, ...patch }));
  const filtered = JSON.stringify(filters) !== JSON.stringify(NO_AUDIT_FILTERS);

  return (
    <Page
      wide
      title={tt("audit.title")}
      description={tt("audit.description")}
    >
      <IntegrityPanel />

      <section className="panel">
        <header className="panel-head">
          <div className="toolbar">
            <select className="select" aria-label={tt("audit.whoActed")} value={filters.actorKind} onChange={(e) => set({ actorKind: e.target.value as AuditFilters["actorKind"], actorId: "" })}>
              <option value="">{tt("audit.anyone")}</option>
              {(Object.keys(ACTOR_KIND_LABEL) as (keyof typeof ACTOR_KIND_LABEL)[]).map((k) => (
                <option key={k} value={k}>
                  {ACTOR_KIND_LABEL[k]}
                </option>
              ))}
            </select>
            {filters.actorKind === "employee" && (
              <select className="select" aria-label={tt("audit.employee")} value={filters.actorId} onChange={(e) => set({ actorId: e.target.value })}>
                <option value="">{tt("audit.anyEmployee")}</option>
                {[...names].map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
              </select>
            )}
            <input className="input" aria-label={tt("audit.action")} placeholder={tt("audit.actionPlaceholder")} value={filters.action} onChange={(e) => set({ action: e.target.value })} />
            <select className="select" aria-label={tt("audit.company")} value={filters.companyId} onChange={(e) => set({ companyId: e.target.value })}>
              <option value="">{tt("audit.anyCompany")}</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
            <select className="select" aria-label={tt("audit.outcome")} value={filters.outcome} onChange={(e) => set({ outcome: e.target.value as AuditFilters["outcome"] })}>
              <option value="">{tt("audit.anyOutcome")}</option>
              {(Object.keys(OUTCOME) as (keyof typeof OUTCOME)[]).map((o) => (
                <option key={o} value={o}>
                  {OUTCOME[o].label}
                </option>
              ))}
            </select>
            {filtered && (
              <Button size="sm" variant="ghost" onClick={() => setFilters(NO_AUDIT_FILTERS)}>
                {tt("audit.clearFilters")}
              </Button>
            )}
          </div>
        </header>
        {log.error && <ErrorState error={log.error} title={tt("audit.readFailed")} onRetry={() => void log.refetch()} />}
        {log.isPending ? (
          <Skeleton lines={6} />
        ) : entries.length === 0 ? (
          <EmptyState icon={ScrollText} title={filtered ? tt("audit.noMatch") : tt("audit.empty")}>
            <p>{filtered ? tt("audit.noMatchBody") : tt("audit.emptyBody")}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table aria-label={tt("audit.entries")} className="table">
              <thead>
                <tr>
                  <th scope="col" aria-label={tt("audit.details")} />
                  <th scope="col">#</th>
                  <th scope="col">{tt("audit.when")}</th>
                  <th scope="col">{tt("audit.who")}</th>
                  <th scope="col">{tt("audit.action")}</th>
                  <th scope="col">{tt("audit.outcome")}</th>
                  <th scope="col">{tt("audit.company")}</th>
                  <th scope="col">{tt("audit.reason")}</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((e) => (
                  <AuditRow
                    key={e.seq}
                    entry={e}
                    who={actorLabel(e.actor, (id) => names.get(id))}
                    company={e.company_id ? (companyName.get(e.company_id) ?? shortId(e.company_id)) : null}
                    open={expanded === e.seq}
                    onToggle={() => setExpanded((s) => (s === e.seq ? null : e.seq))}
                  />
                ))}
              </tbody>
            </table>
          </div>
        )}
        {entries.length > 0 && (
          <footer className="table-foot">
            {tt("audit.nShown", { count: entries.length })}
            {log.hasNextPage && (
              <Button size="sm" onClick={() => void log.fetchNextPage()} busy={log.isFetchingNextPage}>
                {tt("audit.olderEntries")}
              </Button>
            )}
          </footer>
        )}
      </section>
    </Page>
  );
}

function AuditRow({ entry, who, company, open, onToggle }: { entry: AuditEntry; who: string; company: string | null; open: boolean; onToggle: () => void }) {
  const outcome = OUTCOME[entry.outcome];
  return (
    <>
      <tr>
        <td>
          <button type="button" className="icon-btn" aria-expanded={open} aria-label={open ? tt("audit.hideDetails") : tt("audit.showDetails")} onClick={onToggle}>
            {open ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          </button>
        </td>
        <td className="num faint">{entry.seq}</td>
        <td title={formatDateTime(entry.at)}>{formatRelative(entry.at)}</td>
        <td>{who}</td>
        <td className="mono selectable">{entry.action}</td>
        <td>
          <Status tone={outcome.tone}>{outcome.label}</Status>
        </td>
        <td>{company ?? <span className="muted">{tt("tasks.none")}</span>}</td>
        <td className="selectable truncate">{entry.reason ?? <span className="muted">{tt("tasks.none")}</span>}</td>
      </tr>
      {open && (
        <tr>
          <td />
          <td colSpan={7}>
            <dl className="dl selectable">
              <dt>{tt("audit.at")}</dt>
              <dd>{formatDateTime(entry.at)}</dd>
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

/** The result of verifying the chain, with a way to check again. */
function IntegrityPanel() {
  const client = useQueryClient();
  const integrity = useAuditIntegrity();
  const verify = useMutation({
    mutationFn: auditApi.auditVerify,
    onSuccess: (result) => {
      client.setQueryData(queryKeys.auditIntegrity, result);
      toast(result.problems.length === 0 ? "success" : "error", result.problems.length === 0 ? tt("audit.intactToast") : tt("audit.needsAttentionToast"));
    },
    onError: (e) => toast("error", tt("audit.verifyFailed"), e.message),
  });
  const data: AuditIntegrity | null | undefined = integrity.data;
  const report = data?.report ?? null;
  return (
    <Panel
      title={tt("audit.integrity")}
      actions={
        <Button size="sm" onClick={() => verify.mutate()} busy={verify.isPending}>
          {tt("audit.verifyNow")}
        </Button>
      }
    >
      {integrity.error ? (
        <ErrorState compact error={integrity.error} title={tt("audit.resultFailed")} />
      ) : integrity.isPending ? (
        <Skeleton lines={2} />
      ) : !data ? (
        <p className="muted">{tt("audit.notVerified")}</p>
      ) : (
        <div className="stack">
          <p className="integrity-line">
            {data.problems.length === 0 ? <ShieldCheck size={16} aria-hidden className="text-ok" /> : <ShieldAlert size={16} aria-hidden className="text-danger" />}
            <strong>{data.problems.length === 0 ? tt("audit.intact") : tt("audit.needsAttention")}</strong>
            <span className="muted">{tt("audit.checked", { when: formatRelative(data.checked_at) })}</span>
          </p>
          {data.problems.length > 0 && (
            <ul className="plain-list selectable">
              {data.problems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
          {report && (
            <div className="toolbar">
              <Badge>{tt("audit.nChecked", { count: report.entries_checked })}</Badge>
              {report.segments_checked > 0 && <Badge>{tt("audit.nSegments", { count: report.segments_checked })}</Badge>}
              <Badge tone={report.anchor === "missing" ? "danger" : "neutral"}>{describeAnchor(report.anchor)}</Badge>
              <Badge tone={report.tamper_alerts > 0 ? "danger" : "neutral"}>{tt("audit.nTamper", { count: report.tamper_alerts })}</Badge>
              <Badge tone={report.recording_gaps > 0 ? "warn" : "neutral"}>{tt("audit.nGaps", { count: report.recording_gaps })}</Badge>
              <Badge tone={report.lost_entries > 0 ? "warn" : "neutral"}>{tt("audit.nLost", { count: report.lost_entries })}</Badge>
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}
