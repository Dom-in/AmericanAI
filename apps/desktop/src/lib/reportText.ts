/**
 * Shows a built report in the current language. The report arrives in English from aai-analytics
 * (report/sections); this file recognises its titles, column names, fixed values and sentences and
 * reads them from the `reportText` messages. Anything it does not recognise is shown as sent, so a
 * new sentence in the analytics crate appears in English until it is added here.
 */
import type { ReportSection, ReportTable } from "./api-reports";
import { hasMessage, t, type Params } from "./i18n";

const NS = "reportText.";

/** The message for `key`, or null when there is none. */
function msg(key: string, params?: Params): string | null {
  return hasMessage(NS + key) ? t(NS + key, params) : null;
}

export function sectionTitle(section: ReportSection): string {
  return msg(`sec.${section.kind}`) ?? section.title;
}

export function tableTitle(sectionKind: string, table: ReportTable): string {
  return msg(`tbl.${sectionKind}.${table.name}`) ?? table.title;
}

/** The column's name, or null when it has no message (the caller then makes one from the name). */
export function columnText(name: string): string | null {
  return msg(`col.${name}`);
}

/** Columns that hold names and recorded text: their values are shown as recorded. */
const RECORDED = new Set(["account / model", "employee", "department", "account", "account_id", "employee_id", "task_id", "model", "task_kind", "summary", "detail", "bucket", "error_kind", "reason"]);
const SPEND_METHOD = /^linear run-rate: /;

/** A text cell: fixed values are translated, recorded names and text are not. */
export function cellText(column: string, text: string): string {
  if (/^\(.*\)$/.test(text)) return msg(`cell.${text}`) ?? text;
  if (RECORDED.has(column)) return text;
  if (column.endsWith("_coverage")) return coverage(text) ?? reason(text) ?? text;
  if (column === "projection_method_or_reason_withheld") {
    if (SPEND_METHOD.test(text)) return msg("cell.spendMethod") ?? text;
    const why = reason(text);
    return why ? capitalize(why) : text;
  }
  return msg(`cell.${text}`) ?? text;
}

function capitalize(s: string): string {
  return s.charAt(0).toLocaleUpperCase() + s.slice(1);
}

// ---- pieces inside sentences --------------------------------------------------------------------

const LIMITS_REASON = "the provider's remaining limits are not recorded: the gateway stores no rate-limit or quota values from provider responses";

function label(text: string): string | null {
  let m = /^Account "(.*)" this month$/.exec(text);
  if (m) return msg("label.accountMonth", { name: m[1] ?? "" });
  m = /^Time unavailable, "(.*)"$/.exec(text);
  if (m) return msg("label.timeUnavailable", { name: m[1] ?? "" });
  m = /^(.+) - projected month-end spend$/.exec(text);
  if (m) {
    const inner = label(m[1] ?? "");
    return inner === null ? null : msg("label.projected", { label: inner });
  }
  return msg(`label.${text}`);
}

function reason(text: string): string | null {
  if (text === LIMITS_REASON) return msg("reason.limits");
  let m = /^not enough data: a projection needs at least (\d+) complete days this month and (\d+) requests with a recorded cost; there are (\d+) complete day\(s\) and (\d+) such request\(s\)$/.exec(text);
  if (m) return msg("reason.notEnoughData", { days: m[1] ?? "", requests: m[2] ?? "", haveDays: m[3] ?? "", haveRequests: m[4] ?? "" });
  m = /^no (.+) recorded in this selection$/.exec(text);
  if (m && !hasMessage(`${NS}reason.${text}`)) {
    const u = unit(m[1] ?? "");
    return u === null ? null : msg("reason.noUnit", { unit: u });
  }
  m = /^(.+) was not recorded: all (\d+) request\(s\) in this selection failed$/.exec(text);
  if (m) {
    const what = msg(`what.${m[1]}`);
    return what === null ? null : msg("reason.allFailed", { what, n: m[2] ?? "" });
  }
  m = /^(.+) was not recorded for any of the (\d+) completed task\(s\)$/.exec(text);
  if (m) {
    const what = msg(`what.${m[1]}`);
    return what === null ? null : msg("reason.noneOfTasks", { what, n: m[2] ?? "" });
  }
  return msg(`reason.${text}`);
}

function unit(text: string): string | null {
  return msg(`unit.${text}`);
}

/** "known for 41 of 57 requests", with an optional "; note". */
function coverage(text: string): string | null {
  const m = /^known for (\d+) of (\d+) (.+?)(?:; (.+))?$/.exec(text);
  if (!m) return null;
  const u = unit(m[3] ?? "");
  if (u === null) return null;
  const base = msg("coverage", { known: m[1] ?? "", total: m[2] ?? "", unit: u });
  if (base === null || m[4] === undefined) return base;
  const note = coverageNote(m[4]);
  return note === null ? null : msg("coverageNote", { coverage: base, note });
}

function coverageNote(text: string): string | null {
  if (text.startsWith("counted from the durable event log")) return msg("note.eventLog");
  const m = /^(\d+) failed request\(s\) carry no value and are not counted as missing$/.exec(text);
  return m ? msg("note.failedBlank", { n: m[1] ?? "" }) : null;
}

function how(text: string): string | null {
  if (text === "reported by the provider") return msg("how.reported");
  if (text === "entered by the user") return msg("how.user");
  const m = /^computed from (\d+) record\(s\)$/.exec(text);
  return m ? msg("how.computed", { n: m[1] ?? "" }) : null;
}

function range(text: string): string | null {
  let m = /^, range (.+) to (.+)$/.exec(text);
  if (m) return msg("range", { low: m[1] ?? "", high: m[2] ?? "" });
  m = /^, range from (.+) with no upper bound$/.exec(text);
  return m ? msg("rangeOpen", { low: m[1] ?? "" }) : null;
}

function incidentParts(text: string): string | null {
  const parts: string[] = [];
  for (const part of text.split(", ")) {
    const m = /^(\d+) x (.+)$/.exec(part);
    const name = m ? msg(`cell.${m[2]}`) : null;
    if (!m || name === null) return null;
    parts.push(`${name}: ${m[1]}`);
  }
  return parts.join(", ");
}

function dims(text: string): string | null {
  const names = text.split(", ").map((d) => msg(`dim.${d}`));
  return names.some((n) => n === null) ? null : names.join(", ");
}

// ---- sentences ----------------------------------------------------------------------------------

/**
 * Each rule: an English sentence (named groups are its parts) and how to say it. A part is passed
 * through a reader picked by its name's prefix; a reader that does not know a part leaves the whole
 * sentence in English.
 */
type Rule = { re: RegExp; key: string | ((g: Record<string, string | undefined>) => string) };

const MONEY = String.raw`\$[\d.,]+`;
const PCT = String.raw`[\d.]+%`;

const RULES: Rule[] = [
  // Summary.
  { re: /^No model requests were recorded in this selection\.$/, key: "say.noRequests" },
  { re: new RegExp(String.raw`^(?<n>\d+) model request\(s\) were recorded; (?<failed>\d+) failed(?: \((?<share>${PCT})\))?\.$`), key: (g) => (g.share ? "say.requestsRate" : "say.requests") },
  { re: new RegExp(String.raw`^(?<label>.+): at least (?<money>${MONEY}) - a lower bound, because the value is (?<coverage>known for .+)\.$`), key: "say.moneyAtLeast" },
  { re: new RegExp(String.raw`^(?<label>.+): (?<money>${MONEY}) \((?<coverage>known for .+)\)\.$`), key: "say.money" },
  { re: /^Latency: unknown - no successful request was recorded\.$/, key: "say.latencyUnknown" },
  { re: /^(?<label>.+): no monthly limit has been set\.$/, key: "say.noLimit" },
  { re: new RegExp(String.raw`^(?<label>.+): limit (?<limit>${MONEY}); spend so far is unknown - (?<reason>.+)\.$`), key: "say.limitSpendUnknown" },
  { re: new RegExp(String.raw`^(?<label>.+): (?<least>at least )?(?<spend>${MONEY}) of (?<limit>${MONEY}) used(?: \((?:at least )?(?<pct>${PCT})\))?\.$`), key: (g) => (g.least ? "say.usedAtLeast" : "say.used") },
  { re: /^(?<label>.+): the limit has been reached\.$/, key: "say.limitReached" },
  {
    re: new RegExp(String.raw`^(?<label>.+ - projected month-end spend): (?<money>${MONEY})(?<range>, range .+?)?\. This is a projection, not a measurement \(method: .+; (?<n>\d+) complete period\(s\) observed\)\.(?<bound> It is built on a lower bound and understates\.)?$`),
    key: (g) => (g.range ? "say.projectionRange" : "say.projection"),
  },
  { re: /^(?<label>.+ - projected month-end spend): no projection - (?<reason>.+)\.$/, key: "say.noProjection" },
  { re: /^No provider account is connected\.$/, key: "say.noAccount" },
  { re: /^No account has a monthly limit set, so there is nothing to compare spend against\.$/, key: "say.noAccountLimit" },
  { re: new RegExp(String.raw`^(?<failed>\d+) of (?<n>\d+) request\(s\) failed \((?<share>${PCT})\)\.$`), key: "say.failedOf" },
  { re: /^Latency of successful requests: median (?<p50>\d+) ms, 95th percentile (?<p95>\d+) ms, 99th percentile (?<p99>\d+) ms \((?<n>\d+) requests\)\.$/, key: "say.latency" },
  { re: /^(?<fallbacks>\d+) fallback\(s\) and (?<switches>\d+) model switch\(es\) were recorded\.$/, key: "say.switches" },
  { re: /^No provider failure episode began in the period\.$/, key: "say.noOutage" },
  { re: /^(?<n>\d+) provider failure episode\(s\) began in the period; (?<recovered>\d+) recovered, with a mean time to recovery of (?<mean>.+) \(median (?<median>.+), longest (?<longest>.+)\)\.$/, key: "say.outages" },
  { re: /^(?<n>\d+) provider failure episode\(s\) began in the period and none has a recorded recovery yet\.$/, key: "say.outagesOpen" },
  { re: /^No handover report was written in the period\.$/, key: "say.noHandover" },
  { re: new RegExp(String.raw`^(?<n>\d+) handover\(s\) were written; of the (?<ended>\d+) whose run has ended, (?<finished>\d+) continued to completion \((?<share>${PCT})\)\.$`), key: "say.handovers" },
  { re: /^(?<n>\d+) handover\(s\) were written; none of the runs involved has ended yet\.$/, key: "say.handoversOpen" },
  { re: /^No incident was recorded in the period\.$/, key: "say.noIncident" },
  { re: /^(?<n>\d+) incident\(s\) were recorded: (?<parts>.+)\.$/, key: "say.incidents" },
  { re: /^(?<n>\d+) employee row\(s\); (?<done>\d+) task\(s\) were completed in the period by the rows shown\.$/, key: "say.rowsEmployee" },
  { re: /^(?<n>\d+) department row\(s\); (?<done>\d+) task\(s\) were completed in the period by the rows shown\.$/, key: "say.rowsDepartment" },

  // Notes.
  { re: /^(?<label>.+): (?<how>reported by the provider|computed from \d+ record\(s\)|entered by the user); (?<coverage>known for .+?)(?<minimum>; a lower bound, not a total)?\.$/, key: (g) => (g.minimum ? "note.basisMinimum" : "note.basis") },
  { re: /^(?<n>\d+) request\(s\) went to local models and are recorded with no API cost\. Hardware and electricity are not tracked, so this is not a statement that they were free\.$/, key: "note.local" },
  { re: /^The usage table (?<which>by model|by employee) shows the (?<n>\d+) busiest of (?<total>\d+) groups\.$/, key: "note.busiest" },
  { re: /^Time buckets are (?<bucket>Hour|Day|Week|Month) buckets at UTC(?<offset>\S+); weeks start on Monday\.$/, key: "note.buckets" },
  { re: /^Limits are the values the user entered\. Month-end figures are projections by the stated method and are withheld below the stated minimum of data\.$/, key: "note.limits" },
  { re: /^Account spend covers every request on the account in the calendar month, whatever the report's other filters\.$/, key: "note.accountSpend" },
  { re: /^(?<n>\d+) fallback\/switch event\(s\) carry no employee and could not be matched to the company, department or employee filter\.$/, key: "note.unattributed" },
  { re: /^Latency percentiles use the nearest-rank method over successful requests: each is a duration that was actually recorded\.$/, key: "note.latency" },
  { re: /^Showing (?<n>\d+) of (?<total>\d+) rows\.$/, key: "note.showingRows" },
  { re: /^No composite productivity score is computed; the components are shown side by side\.$/, key: "note.noScore" },
  { re: /^Tasks are attributed to their current assignee: /, key: "note.assignee" },
  { re: /^First-time acceptance = /, key: "note.firstTime" },
  { re: /^Cycle time = started_at to completed_at; /, key: "note.cycleTime" },
  { re: /^Cost per completed task = /, key: "note.costPerTask" },
  { re: /^Showing the (?<n>\d+) most recent of (?<total>\d+) incidents\.$/, key: "note.showingIncidents" },
  { re: /^Incidents are: agent runs that failed, /, key: "note.incidents" },
  { re: /^A failure episode runs from an account's first recorded change /, key: "note.outage" },
  { re: /^Handover success = /, key: "note.handover" },
  { re: /^The (?<dims>.+) filter does not apply to (?<what>.+) and was not used there\.$/, key: "note.filterIgnored" },

  // Generic forms last: a more specific sentence above wins.
  { re: /^(?<label>.+): unknown - (?<reason>.+)\.$/, key: "say.unknownBecause" },
  { re: /^(?<label>.+): unknown\.$/, key: "say.unknown" },
];

/** Reads one named part; null when it is not known. */
function part(name: string, value: string): string | null {
  switch (name) {
    case "label":
      return label(value);
    case "reason":
      return reason(value);
    case "coverage":
      return coverage(value);
    case "how":
      return how(value);
    case "range":
      return range(value);
    case "parts":
      return incidentParts(value);
    case "dims":
      return dims(value);
    case "what":
    case "which":
      return msg(`${name}.${value}`);
    case "bucket":
      return msg(`bucket.${value}`);
    case "share":
      return value;
    case "pct":
      return ` (${value})`;
    case "least":
    case "minimum":
    case "bound":
      return "";
    default:
      return value;
  }
}

/** A sentence of a report's summary or notes in the current language, or null when it is not known. */
export function reportLine(line: string): string | null {
  for (const rule of RULES) {
    const m = rule.re.exec(line);
    if (!m) continue;
    const groups = m.groups ?? {};
    const params: Params = {};
    for (const [name, value] of Object.entries(groups)) {
      if (value === undefined) {
        params[name] = "";
        continue;
      }
      const read = part(name, value);
      if (read === null) return null;
      params[name] = read;
    }
    if (params.pct === undefined) params.pct = "";
    // "used" sentences show the share as "{share}"; the "at least" form marks it as a minimum.
    if ("pct" in groups) params.share = groups.pct ? (groups.least ? ` (≥ ${groups.pct})` : ` (${groups.pct})`) : "";
    const key = typeof rule.key === "string" ? rule.key : rule.key(groups);
    const text = msg(key, params);
    if (text === null) return null;
    return groups.bound ? `${text} ${msg("say.projectionLowerBound") ?? ""}`.trim() : text;
  }
  return null;
}

/** The lines in the current language; `untranslated` counts those shown as sent. */
export function reportLines(lines: readonly string[]): { text: string; translated: boolean }[] {
  return lines.map((line) => {
    const text = reportLine(line);
    return text === null ? { text: line, translated: false } : { text, translated: true };
  });
}
