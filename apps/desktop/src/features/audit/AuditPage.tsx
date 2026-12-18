import { useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, ScrollText, ShieldAlert, ShieldCheck } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { api } from "@/lib/api";
import { auditApi, type AuditEntry, type AuditIntegrity } from "@/lib/api-audit";
import { ACTOR_KIND_LABEL, NO_AUDIT_FILTERS, OUTCOME, actorLabel, describeAnchor, shortId, type AuditFilters } from "@/lib/audit";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative, plural } from "@/lib/format";
import { useAuditIntegrity, useAuditLog, useCompanies } from "@/lib/queries";
import { toast } from "@/lib/toast";

export function AuditPage() {
  const [filters, setFilters] = useState<AuditFilters>(NO_AUDIT_FILTERS);
  const [expanded, setExpanded] = useState<number | null>(null);
  const companies = useCompanies();
  const log = useAuditLog(filters);
  const entries = log.data?.pages.flatMap((p) => p.entries) ?? [];

  // Employee names across companies, so entries say who acted.
  const orgs = useQueries({ queries: (companies.data ?? []).map((c) => ({ queryKey: queryKeys.orgView(c.id, true), queryFn: () => api.orgView(c.id, true) })) });
  const names = useMemo(() => new Map(orgs.flatMap((o) => (o.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name] as const))), [orgs]);
  const companyName = useMemo(() => new Map((companies.data ?? []).map((c) => [c.id, c.name])), [companies.data]);
  const set = (patch: Partial<AuditFilters>) => setFilters((f) => ({ ...f, ...patch }));
  const filtered = JSON.stringify(filters) !== JSON.stringify(NO_AUDIT_FILTERS);

  return (
    <Page
      wide
      title="Audit log"
      description="The tamper-evident security trail: every decision a person made, every refusal, and security-relevant events. Each entry is chained to the one before it."
    >
      <IntegrityPanel />

      <section className="panel">
        <header className="panel-head">
          <div className="toolbar">
            <select className="select" aria-label="Who acted" value={filters.actorKind} onChange={(e) => set({ actorKind: e.target.value as AuditFilters["actorKind"], actorId: "" })}>
              <option value="">Anyone</option>
              {(Object.keys(ACTOR_KIND_LABEL) as (keyof typeof ACTOR_KIND_LABEL)[]).map((k) => (
                <option key={k} value={k}>
                  {ACTOR_KIND_LABEL[k]}
                </option>
              ))}
            </select>
            {filters.actorKind === "employee" && (
              <select className="select" aria-label="Employee" value={filters.actorId} onChange={(e) => set({ actorId: e.target.value })}>
                <option value="">Any employee</option>
                {[...names].map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
              </select>
            )}
            <input className="input" aria-label="Action" placeholder="Action, e.g. task. or approval.approve_high" value={filters.action} onChange={(e) => set({ action: e.target.value })} />
            <select className="select" aria-label="Company" value={filters.companyId} onChange={(e) => set({ companyId: e.target.value })}>
              <option value="">Any company</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
            <select className="select" aria-label="Outcome" value={filters.outcome} onChange={(e) => set({ outcome: e.target.value as AuditFilters["outcome"] })}>
              <option value="">Any outcome</option>
              {(Object.keys(OUTCOME) as (keyof typeof OUTCOME)[]).map((o) => (
                <option key={o} value={o}>
                  {OUTCOME[o].label}
                </option>
              ))}
            </select>
            {filtered && (
              <Button size="sm" variant="ghost" onClick={() => setFilters(NO_AUDIT_FILTERS)}>
                Clear filters
              </Button>
            )}
          </div>
        </header>
        {log.error && <ErrorState error={log.error} title="The audit log could not be read" onRetry={() => void log.refetch()} />}
        {log.isPending ? (
          <Skeleton lines={6} />
        ) : entries.length === 0 ? (
          <EmptyState icon={ScrollText} title={filtered ? "No entries match these filters" : "The audit trail is empty"}>
            <p>{filtered ? "Clear the filters to see the whole trail." : "Entries appear when someone decides on an approval, reviews work, or the security service refuses something."}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th aria-label="Details" />
                  <th>#</th>
                  <th>When</th>
                  <th>Who</th>
                  <th>Action</th>
                  <th>Outcome</th>
                  <th>Company</th>
                  <th>Reason</th>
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
            {plural(entries.length, "entry", "entries")} shown
            {log.hasNextPage && (
              <Button size="sm" onClick={() => void log.fetchNextPage()} busy={log.isFetchingNextPage}>
                Older entries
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
          <button type="button" className="icon-btn" aria-expanded={open} aria-label={open ? "Hide details" : "Show details"} onClick={onToggle}>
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
        <td>{company ?? <span className="muted">None</span>}</td>
        <td className="selectable truncate">{entry.reason ?? <span className="muted">None</span>}</td>
      </tr>
      {open && (
        <tr>
          <td />
          <td colSpan={7}>
            <dl className="dl selectable">
              <dt>At</dt>
              <dd>{formatDateTime(entry.at)}</dd>
              <dt>Resource</dt>
              <dd className="mono">
                {entry.resource_kind}
                {entry.resource_id ? ` ${entry.resource_id}` : ""}
              </dd>
              {entry.risk && (
                <>
                  <dt>Risk</dt>
                  <dd>{entry.risk}</dd>
                </>
              )}
              {entry.actor.session_id && (
                <>
                  <dt>Session</dt>
                  <dd className="mono">{entry.actor.session_id}</dd>
                </>
              )}
              <dt>Details</dt>
              <dd>
                <pre className="code-plain">{JSON.stringify(entry.details, null, 2)}</pre>
              </dd>
              <dt>Hash</dt>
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
      toast(result.problems.length === 0 ? "success" : "error", result.problems.length === 0 ? "The audit trail is intact" : "The audit trail needs attention");
    },
    onError: (e) => toast("error", "The audit trail could not be verified", e.message),
  });
  const data: AuditIntegrity | null | undefined = integrity.data;
  const report = data?.report ?? null;
  return (
    <Panel
      title="Integrity"
      actions={
        <Button size="sm" onClick={() => verify.mutate()} busy={verify.isPending}>
          Verify now
        </Button>
      }
    >
      {integrity.error ? (
        <ErrorState compact error={integrity.error} title="The verification result could not be loaded" />
      ) : integrity.isPending ? (
        <Skeleton lines={2} />
      ) : !data ? (
        <p className="muted">The trail has not been verified in this session yet.</p>
      ) : (
        <div className="stack">
          <p className="integrity-line">
            {data.problems.length === 0 ? <ShieldCheck size={16} aria-hidden className="text-ok" /> : <ShieldAlert size={16} aria-hidden className="text-danger" />}
            <strong>{data.problems.length === 0 ? "Intact and complete" : "Needs attention"}</strong>
            <span className="muted">checked {formatRelative(data.checked_at)}</span>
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
              <Badge>{plural(report.entries_checked, "entry", "entries")} checked</Badge>
              {report.segments_checked > 0 && <Badge>{plural(report.segments_checked, "sealed segment")}</Badge>}
              <Badge tone={report.anchor === "missing" ? "danger" : "neutral"}>{describeAnchor(report.anchor)}</Badge>
              <Badge tone={report.tamper_alerts > 0 ? "danger" : "neutral"}>{plural(report.tamper_alerts, "tampering alert")}</Badge>
              <Badge tone={report.recording_gaps > 0 ? "warn" : "neutral"}>{plural(report.recording_gaps, "recording gap")}</Badge>
              <Badge tone={report.lost_entries > 0 ? "warn" : "neutral"}>{plural(report.lost_entries, "lost entry", "lost entries")}</Badge>
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}
