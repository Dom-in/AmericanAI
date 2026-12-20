import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { CheckupReport, Finding } from "@/lib/api-checkup";
import { Checks, Outcome } from "./CheckupPage";
import { FindingItem } from "./FindingItem";

const finding = (extra: Partial<Finding> = {}): Finding => ({ id: "backup.old", kind: "problem", severity: "warn", title: "No recent backup", explanation: "The last one is 30 days old.", subject: null, details: ["Made on 1 November"], fix: null, ...extra });
const report = (findings: Finding[], couldNotCheck = false): CheckupReport => ({
  generated_at: "2026-12-20T10:00:00Z",
  findings,
  checks: [{ group: "backups", area: "Backups", status: { status: "ran", findings: findings.length } }, ...(couldNotCheck ? [{ group: "disk", area: "Disk space", status: { status: "could_not_check" as const, reason: "no access" } }] : [])],
});
const outcome = (r: CheckupReport) => renderToStaticMarkup(createElement(Outcome, { report: r }));
const item = (f: Finding) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, createElement(FindingItem, { finding: f }))));

describe("health check outcome", () => {
  it("says everything is fine only when every check ran and found nothing", () => {
    expect(outcome(report([]))).toContain("Everything looks fine");
    const incomplete = outcome(report([], true));
    expect(incomplete).not.toContain("Everything looks fine");
    expect(incomplete).toContain("1 check could not run");
  });

  it("counts what was found and what is urgent", () => {
    const html = outcome(report([finding(), finding({ id: "x", severity: "high" })]));
    expect(html).toContain("2 things to look at");
    expect(html).toContain("1 needs attention soon");
    expect(html).toContain("is-danger");
    expect(outcome(report([finding()]))).toContain("is-warn");
  });

  it("opens the list of checks when one could not run, with the reason", () => {
    expect(renderToStaticMarkup(createElement(Checks, { report: report([]) }))).not.toContain("open=");
    const html = renderToStaticMarkup(createElement(Checks, { report: report([], true) }));
    expect(html).toContain("open=");
    expect(html).toContain("no access");
  });
});

describe("FindingItem", () => {
  it("leads with plain text and keeps ids and raw details closed", () => {
    const html = item(finding());
    expect(html.indexOf("No recent backup")).toBeLessThan(html.indexOf("<details"));
    expect(html.indexOf("backup.old")).toBeGreaterThan(html.indexOf("<details"));
    expect(html).toContain("Made on 1 November");
  });

  it("offers the fix by its own label, and no button when there is none", () => {
    expect(item(finding({ fix: { label: "Open Backups", action: "open_screen", route: "/backups" } }))).toContain("Open Backups");
    expect(item(finding())).not.toContain("<button");
  });

  it("does not call a check that could not run a problem", () => {
    const html = item(finding({ kind: "could_not_check", severity: "high" }));
    expect(html).toContain("Could not check");
    expect(html).not.toContain("Act soon");
  });
});
