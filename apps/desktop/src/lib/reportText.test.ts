import { afterEach, describe, expect, it } from "vitest";
import { LOCALES, loadLocale, setLocale } from "./i18n";
import { cellText, reportLine, reportLines, sectionTitle, tableTitle } from "./reportText";
import { columnLabel } from "./reports";
import type { ReportSection, ReportTable } from "./api-reports";

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));
afterEach(() => setLocale("en"));

/** Sentences as aai-analytics writes them (report/sections and the helpers they use). */
const SENTENCES = [
  "No model requests were recorded in this selection.",
  "57 model request(s) were recorded; 3 failed (5.3%).",
  "57 model request(s) were recorded; 0 failed.",
  "Recorded cost: $12.34 (known for 41 of 57 requests).",
  "Recorded cost: at least $12.34 - a lower bound, because the value is known for 41 of 57 requests.",
  "Recorded cost: unknown - not recorded.",
  "Company budget this month: no monthly limit has been set.",
  'Account "Work key" this month: $4.10 of $20.00 used (20.5%).',
  'Account "Work key" this month: at least $4.10 of $20.00 used (at least 20.5%).',
  'Account "Work key" this month: the limit has been reached.',
  'Account "Work key" this month - projected month-end spend: $18.00, range $15.00 to $21.00. This is a projection, not a measurement (method: linear run-rate: x; 9 complete period(s) observed).',
  'Account "Work key" this month - projected month-end spend: $18.00. This is a projection, not a measurement (method: linear run-rate: x; 9 complete period(s) observed). It is built on a lower bound and understates.',
  "Company budget this month - projected month-end spend: no projection - not enough data: a projection needs at least 3 complete days this month and 10 requests with a recorded cost; there are 1 complete day(s) and 4 such request(s).",
  "No provider account is connected.",
  "No account has a monthly limit set, so there is nothing to compare spend against.",
  "3 of 57 request(s) failed (5.3%).",
  "Latency of successful requests: median 820 ms, 95th percentile 2400 ms, 99th percentile 4100 ms (54 requests).",
  "Latency: unknown - no successful request was recorded.",
  "2 fallback(s) and 1 model switch(es) were recorded.",
  "No provider failure episode began in the period.",
  "2 provider failure episode(s) began in the period; 2 recovered, with a mean time to recovery of 4m 10s (median 3m 0s, longest 5m 20s).",
  "1 provider failure episode(s) began in the period and none has a recorded recovery yet.",
  "No handover report was written in the period.",
  "4 handover(s) were written; of the 3 whose run has ended, 2 continued to completion (66.7%).",
  "4 handover(s) were written; none of the runs involved has ended yet.",
  "No incident was recorded in the period.",
  "3 incident(s) were recorded: 2 x agent run failed, 1 x emergency stop.",
  "5 employee row(s); 12 task(s) were completed in the period by the rows shown.",
  "2 department row(s); 12 task(s) were completed in the period by the rows shown.",
  // Notes.
  "Requests: computed from 57 record(s); known for 57 of 57 requests.",
  "Cost: computed from 57 record(s); known for 41 of 57 requests; 2 failed request(s) carry no value and are not counted as missing; a lower bound, not a total.",
  'Time unavailable, "Work key": computed from 4 record(s); known for 4 of 4 recorded health changes; counted from the durable event log; an event the log writer dropped while lagging was never stored and cannot be counted.',
  "Handover success rate: unknown - no handover was written in this selection.",
  "3 request(s) went to local models and are recorded with no API cost. Hardware and electricity are not tracked, so this is not a statement that they were free.",
  "The usage table by model shows the 25 busiest of 40 groups.",
  "Time buckets are Day buckets at UTC+01:00; weeks start on Monday.",
  "Limits are the values the user entered. Month-end figures are projections by the stated method and are withheld below the stated minimum of data.",
  "Remaining provider quota: unknown - the provider's remaining limits are not recorded: the gateway stores no rate-limit or quota values from provider responses.",
  "Account spend covers every request on the account in the calendar month, whatever the report's other filters.",
  "2 fallback/switch event(s) carry no employee and could not be matched to the company, department or employee filter.",
  "Latency percentiles use the nearest-rank method over successful requests: each is a duration that was actually recorded.",
  "Showing 25 of 30 rows.",
  "No composite productivity score is computed; the components are shown side by side.",
  "Tasks are attributed to their current assignee: who owned a task at the time of a past status change is not recorded.",
  "First-time acceptance = of the tasks completed in the period that entered reviewing or testing at least once, the share never sent back to in_progress.",
  "Cycle time = started_at to completed_at; lead time = created_at to completed_at; both over tasks completed in the period, nearest-rank percentiles.",
  "Cost per completed task = recorded model cost of the completed tasks / completed tasks with at least one usage record; a lower bound when a request has no recorded cost.",
  "Showing the 25 most recent of 31 incidents.",
  "Incidents are: agent runs that failed, emergency stops, runs recovered after an interruption, tool executions whose outcome was never confirmed, tasks that moved to failed, accounts that became unavailable, and failed workflows. Emergency stops and account outages are listed whatever the company filter.",
  "A failure episode runs from an account's first recorded change to degraded or unavailable until its next recorded change to healthy.",
  "Handover success = handovers whose run later completed / handovers whose run ended; a handover followed by another handover, or whose run is still open, is not decided.",
  "The company filter does not apply to router statistics and was not used there.",
];

describe("report sentences", () => {
  it("knows every sentence the report writes, in every language", async () => {
    for (const { code } of LOCALES) {
      await setLocale(code);
      for (const s of SENTENCES) {
        const text = reportLine(s);
        expect(text, `${code}: ${s}`).not.toBeNull();
        expect(text, `${code}: ${s}`).not.toMatch(/\{\w+\}|reportText\./);
      }
    }
  });

  it("reads the parts of a sentence", async () => {
    await setLocale("pl");
    expect(reportLine("57 model request(s) were recorded; 3 failed (5.3%).")).toBe("Zapisane żądania do AI: 57; nieudane: 3 (5.3%).");
    expect(reportLine('Account "Work key" this month: $4.10 of $20.00 used (20.5%).')).toBe("Konto „Work key” w tym miesiącu: wykorzystano $4.10 z $20.00 (20.5%).");
    expect(reportLine("3 incident(s) were recorded: 2 x agent run failed, 1 x emergency stop.")).toBe("Zapisane incydenty: 3 (Praca pracownika nie powiodła się: 2, Awaryjne zatrzymanie: 1).");
    await setLocale("en");
    expect(reportLine("Recorded cost: unknown - not recorded.")).toBe("Recorded cost: unknown, because not recorded.");
  });

  it("leaves a sentence it does not know, or one with an unknown part, as sent", async () => {
    await setLocale("pl");
    expect(reportLine("Something new happened.")).toBeNull();
    expect(reportLine("Recorded cost: unknown - a reason added later.")).toBeNull();
    expect(reportLine("To make provider limits known, the gateway would need to record: x.")).toBeNull();
    expect(reportLines(["Something new.", "No incident was recorded in the period."]).map((l) => l.translated)).toEqual([false, true]);
  });
});

describe("report titles, columns and values", () => {
  const section = { kind: "usage", title: "AI usage", narrative: [], tables: [], notes: [], data: null } satisfies ReportSection;
  const table = { name: "by_model", title: "Usage by account and model", columns: [], rows: [] } satisfies ReportTable;

  it("translates titles and column names, and keeps a name it does not know readable", async () => {
    await setLocale("pl");
    expect(sectionTitle(section)).toBe("Użycie AI");
    expect(tableTitle("usage", table)).toBe("Użycie według konta i modelu");
    expect(tableTitle("usage", { ...table, name: "new_table", title: "New table" })).toBe("New table");
    expect(columnLabel("cost_usd")).toBe("Koszt ($)");
    expect(columnLabel("brand_new_usd")).toBe("Brand new ($)");
  });

  it("translates fixed values but not recorded names", async () => {
    await setLocale("pl");
    expect(cellText("kind", "fallback")).toBe("Przełączenie na zapasowe");
    expect(cellText("employee", "(no employee recorded)")).toBe("(nie zapisano pracownika)");
    expect(cellText("account", "fatal")).toBe("fatal");
    expect(cellText("health_now", "degraded")).toBe("Ma problemy");
    expect(cellText("cost_coverage", "known for 39 of 41 requests")).toBe("znane dla 39 z 41 (żądania)");
    expect(cellText("spend_coverage", "no monthly limit has been set")).toBe("nie ustawiono limitu miesięcznego");
    expect(cellText("projection_method_or_reason_withheld", "linear run-rate: known spend so far")).toMatch(/^Wydatki od początku/);
  });
});
