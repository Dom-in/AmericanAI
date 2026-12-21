import { useQuery } from "@tanstack/react-query";
import { ClipboardCopy, FileBarChart, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { Button, EmptyState, ErrorState, IconButton, Page, Section, Segmented, Skeleton } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { REPORT_KINDS, reportsApi, type RangePreset, type ReportKind, type ReportRequest, type ReportSection, type ReportTable } from "@/lib/api-reports";
import { copyText } from "@/lib/clipboard";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t as tt, useLocale } from "@/lib/i18n";
import { useCompanies } from "@/lib/queries";
import { utcOffsetMinutes } from "@/lib/ranges";
import { REPORT_KIND, REPORT_PERIODS, columnLabel, formatCell, isNumericCell } from "@/lib/reports";
import { cellText, reportLines, sectionTitle, tableTitle } from "@/lib/reportText";
import "../records/records.css";

export function ReportsPage() {
  const companies = useCompanies();
  const [kind, setKind] = useState<ReportKind>("cost");
  const [preset, setPreset] = useState<RangePreset>("last30_days");
  const [company, setCompany] = useState<string>("");
  const request: ReportRequest = useMemo(() => ({ kind, preset, company: company === "" ? null : company, utc_offset_minutes: utcOffsetMinutes() }), [kind, preset, company]);
  const report = useQuery({ queryKey: queryKeys.report(request), queryFn: () => reportsApi.build(request), enabled: hasBackend() });
  const built = report.data;
  const widest = preset === "all_time" && company === "";

  return (
    <Page
      title={tt("reports.title")}
      description={REPORT_KIND[kind].description}
      actions={
        <>
          <IconButton icon={RefreshCw} label={tt("reports.refresh")} disabled={report.isFetching} onClick={() => void report.refetch()} />
          <Button icon={ClipboardCopy} disabled={!built || built.nothing_recorded} onClick={() => built && void copyText(built.markdown, tt("reports.copied"))}>
            {tt("records.reports.copy")}
          </Button>
        </>
      }
    >
      <div className="toolbar">
        <Segmented label={tt("reports.report")} value={kind} options={REPORT_KINDS.map((k) => ({ value: k, label: REPORT_KIND[k].label }))} onChange={setKind} />
        <span className="toolbar-spacer" />
        <select className="select" aria-label={tt("reports.period")} value={preset} onChange={(e) => setPreset(e.target.value as RangePreset)}>
          {REPORT_PERIODS.map((p) => (
            <option key={p.value} value={p.value}>
              {p.label}
            </option>
          ))}
        </select>
        {(companies.data ?? []).length > 0 && (
          <select className="select" aria-label={tt("reports.company")} value={company} onChange={(e) => setCompany(e.target.value)}>
            <option value="">{tt("reports.allCompanies")}</option>
            {(companies.data ?? []).map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        )}
      </div>

      {report.error ? (
        <ErrorState error={report.error} title={tt("reports.buildFailed")} onRetry={() => void report.refetch()} />
      ) : report.isPending ? (
        <Skeleton lines={8} />
      ) : !built ? null : built.nothing_recorded ? (
        <div className="rec-empty">
          <EmptyState
            icon={FileBarChart}
            title={tt("reports.nothingRecorded")}
            actions={
              widest ? undefined : (
                <Button
                  onClick={() => {
                    setPreset("all_time");
                    setCompany("");
                  }}
                >
                  {tt("records.reports.showAll")}
                </Button>
              )
            }
          >
            <p>{tt(`reports.empty.${kind}`)}</p>
          </EmptyState>
        </div>
      ) : (
        <>
          {built.report.sections.map((s) => (
            <SectionView key={s.kind} section={s} />
          ))}
          <p className="rec-foot">
            {tt("reports.computed", {
              range: built.report.range.open_start ? tt("reports.period.all_time.label") : tt("reports.rangeTo", { start: formatDateTime(built.report.range.start), end: formatDateTime(built.report.range.end) }),
              when: formatRelative(built.report.generated_at),
            })}
          </p>
        </>
      )}
    </Page>
  );
}

function SectionView({ section }: { section: ReportSection }) {
  const locale = useLocale();
  const narrative = reportLines(section.narrative);
  const notes = reportLines(section.notes);
  // A line the screen cannot translate yet is shown as the report sent it, in English.
  const english = locale !== "en" && [...narrative, ...notes].some((l) => !l.translated);
  return (
    <Section title={sectionTitle(section)}>
      {narrative.length > 0 && (
        <div className="rec-lead">
          {narrative.map((line, i) => (
            <p key={i} className="selectable" lang={line.translated ? undefined : "en"}>
              {line.text}
            </p>
          ))}
        </div>
      )}
      {section.tables.map((t) => (
        <TableView key={t.name} sectionKind={section.kind} table={t} />
      ))}
      {notes.length > 0 && (
        <ul className="rec-notes selectable">
          {english && <li className="muted">{tt("reportText.note.someEnglish")}</li>}
          {notes.map((n, i) => (
            <li key={i} lang={n.translated ? undefined : "en"}>
              {n.text}
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

function TableView({ sectionKind, table }: { sectionKind: string; table: ReportTable }) {
  const title = tableTitle(sectionKind, table);
  return (
    <div className="rec-day">
      <h3 className="rec-day-title">{title}</h3>
      {table.rows.length === 0 ? (
        <p className="rec-foot">{tt("reports.noRows")}</p>
      ) : (
        <div className="rec-table">
          <table aria-label={title} className="table">
            <thead>
              <tr>
                {table.columns.map((c, i) => (
                  <th scope="col" key={c} className={table.rows[0]?.[i] && isNumericCell(table.rows[0][i]) ? "col-num" : undefined}>
                    {columnLabel(c)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {table.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((cell, i) => (
                    <td key={i} className={isNumericCell(cell) ? "col-num" : cell.t === "unknown" ? cellAlign(table, i) : "selectable"}>
                      {cell.t === "text" ? cellText(table.columns[i] ?? "", cell.v) : formatCell(cell)}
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

/** An unknown value sits where the column's numbers sit. */
function cellAlign(table: ReportTable, column: number): string {
  return table.rows.some((row) => row[column] && isNumericCell(row[column])) ? "col-num muted" : "muted";
}
