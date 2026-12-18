/**
 * Reports (aai-analytics: report/mod.rs, report/table.rs, range.rs; aai-app:
 * reports.rs). Same mirroring rules as `api.ts`. Section `data` (the full
 * structured result) is not used by the screen and is typed as unknown.
 */
import { call, type CompanyId, type IsoDateTime } from "./api";

/** aai-app `ReportKind`. */
export const REPORT_KINDS = ["cost", "performance", "workforce"] as const;
export type ReportKind = (typeof REPORT_KINDS)[number];

/** `RangePreset` (serde snake_case: a digit is not a word boundary). */
export type RangePreset = "today" | "yesterday" | "last24_hours" | "last7_days" | "last30_days" | "last90_days" | "this_week" | "last_week" | "this_month" | "last_month" | "all_time";

/** `report::table::Cell` (adjacently tagged). */
export type Cell =
  | { t: "text"; v: string }
  | { t: "int"; v: number }
  | { t: "number"; v: number }
  | { t: "money"; v: number }
  | { t: "percent"; v: number }
  | { t: "duration"; v: number }
  | { t: "bool"; v: boolean }
  | { t: "time"; v: IsoDateTime }
  | { t: "unknown" };

export interface ReportTable {
  name: string;
  title: string;
  columns: string[];
  rows: Cell[][];
}

export interface ReportSection {
  kind: string;
  title: string;
  narrative: string[];
  tables: ReportTable[];
  notes: string[];
  data: unknown;
}

export interface TimeRange {
  start: IsoDateTime;
  end: IsoDateTime;
  /** Minutes east of UTC. */
  offset: number;
  open_start: boolean;
}

export interface Report {
  title: string;
  definition: unknown;
  generated_at: IsoDateTime;
  range: TimeRange;
  bucket: "hour" | "day" | "week" | "month";
  sections: ReportSection[];
}

/** aai-app `ReportRequest` (`deny_unknown_fields`). */
export interface ReportRequest {
  kind: ReportKind;
  company: CompanyId | null;
  preset: RangePreset;
  utc_offset_minutes: number;
}

/** aai-app `BuiltReport`. */
export interface BuiltReport {
  report: Report;
  markdown: string;
  nothing_recorded: boolean;
}

export const reportsApi = {
  build: (request: ReportRequest) => call<BuiltReport>("report_build", { request }),
} as const;
