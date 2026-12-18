import { useQuery } from "@tanstack/react-query";
import { ClipboardCopy, FileBarChart, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { Button, EmptyState, ErrorState, Page, Panel, Segmented, Skeleton } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { REPORT_KINDS, reportsApi, type RangePreset, type ReportKind, type ReportRequest, type ReportSection, type ReportTable } from "@/lib/api-reports";
import { copyText } from "@/lib/clipboard";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useCompanies } from "@/lib/queries";
import { utcOffsetMinutes } from "@/lib/ranges";
import { REPORT_KIND, REPORT_PERIODS, columnLabel, formatCell, isNumericCell } from "@/lib/reports";
import { t as tt } from "@/lib/i18n";

export function ReportsPage() {
  const companies = useCompanies();
  const [kind, setKind] = useState<ReportKind>("cost");
  const [preset, setPreset] = useState<RangePreset>("last30_days");
  const [company, setCompany] = useState<string>("");
  const request: ReportRequest = useMemo(() => ({ kind, preset, company: company === "" ? null : company, utc_offset_minutes: utcOffsetMinutes() }), [kind, preset, company]);
  const report = useQuery({ queryKey: queryKeys.report(request), queryFn: () => reportsApi.build(request), enabled: hasBackend() });
  const built = report.data;

  return (
    <Page
      wide
      title={tt("reports.title")}
      description={tt("reports.description")}
      actions={
        <>
          <Button icon={RefreshCw} onClick={() => void report.refetch()} busy={report.isFetching}>
            {tt("reports.refresh")}
          </Button>
          <Button icon={ClipboardCopy} disabled={!built} onClick={() => built && void copyText(built.markdown, tt("reports.copied"))}>
            {tt("reports.copyMarkdown")}
          </Button>
        </>
      }
    >
      <section className="panel">
        <header className="panel-head">
          <div className="toolbar">
            <Segmented label={tt("reports.report")} value={kind} options={REPORT_KINDS.map((k) => ({ value: k, label: REPORT_KIND[k].label }))} onChange={setKind} />
            <select className="select" aria-label={tt("reports.period")} value={preset} onChange={(e) => setPreset(e.target.value as RangePreset)}>
              {REPORT_PERIODS.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>
            <select className="select" aria-label={tt("reports.company")} value={company} onChange={(e) => setCompany(e.target.value)}>
              <option value="">{tt("reports.allCompanies")}</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>
        </header>
        <div className="panel-body">
          <p className="muted">{REPORT_KIND[kind].description}</p>
          {built && (
            <p className="faint">
              {tt("reports.computed", { range: built.report.range.open_start ? tt("reports.period.all_time.label") : tt("reports.rangeTo", { start: formatDateTime(built.report.range.start), end: formatDateTime(built.report.range.end) }), when: formatRelative(built.report.generated_at) })}
            </p>
          )}
        </div>
      </section>

      {report.error ? (
        <ErrorState error={report.error} title={tt("reports.buildFailed")} onRetry={() => void report.refetch()} />
      ) : report.isPending ? (
        <Skeleton lines={8} />
      ) : !built ? null : built.nothing_recorded ? (
        <EmptyState icon={FileBarChart} title={tt("reports.nothingRecorded")}>
          <p>
            {tt(`reports.empty.${kind}`)} {tt("reports.tryLonger")}
          </p>
        </EmptyState>
      ) : (
        built.report.sections.map((s) => <SectionView key={s.kind} section={s} />)
      )}
    </Page>
  );
}

function SectionView({ section }: { section: ReportSection }) {
  return (
    <Panel title={section.title}>
      <div className="stack">
        {section.narrative.map((line) => (
          <p key={line} className="selectable">
            {line}
          </p>
        ))}
        {section.tables.map((t) => (
          <TableView key={t.name} table={t} />
        ))}
        {section.notes.length > 0 && (
          <ul className="plain-list muted selectable">
            {section.notes.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        )}
      </div>
    </Panel>
  );
}

function TableView({ table }: { table: ReportTable }) {
  return (
    <div className="stack">
      <h3 className="report-table-title">{table.title}</h3>
      {table.rows.length === 0 ? (
        <p className="muted">{tt("reports.noRows")}</p>
      ) : (
        <div className="table-wrap">
          <table aria-label={table.title} className="table">
            <thead>
              <tr>
                {table.columns.map((c, i) => (
                  <th scope="col" key={c} className={table.rows[0]?.[i] && isNumericCell(table.rows[0][i]) ? "num" : undefined}>
                    {columnLabel(c)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {table.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((cell, i) => (
                    <td key={i} className={isNumericCell(cell) ? "num" : cell.t === "unknown" ? "muted" : "selectable"}>
                      {formatCell(cell)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
