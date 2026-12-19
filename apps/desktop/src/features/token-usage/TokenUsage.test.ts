/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { EMPTY_REPORT, pendingApi, REPORT, SAVINGS } from "./fixtures.test-data";
import { TokenUsage, TokenUsageBody, type TokenUsageBodyProps } from "./TokenUsage";

const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"');

function body(extra: Partial<TokenUsageBodyProps> = {}) {
  return renderToStaticMarkup(createElement(TokenUsageBody, { report: REPORT, savings: SAVINGS, periodLabel: "7 days", ...extra }));
}

describe("TokenUsage", () => {
  it("shows only a loading state until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(TokenUsage, { api: pendingApi, now: new Date("2026-12-18T12:00:00Z") }));
    expect(html).toContain(">Token use<");
    expect(html).toContain("All companies");
    expect(html).not.toContain("metric-strip");
    expect(html).not.toContain("<table");
  });
});

describe("TokenUsageBody", () => {
  it("says so when there was no usage, with no chart or zeros", () => {
    const text = textOf(body({ report: EMPTY_REPORT }));
    expect(text).toContain("No model requests in this period (7 days)");
    expect(text).not.toContain("Known cost");
  });

  it("shows totals with cache-hit rate, thinking share and partial reporting", () => {
    const text = textOf(body());
    expect(text).toContain("Input tokens 255K 42 requests");
    expect(text).toContain("Cached input 42K 28% cache-hit rate, reported by 20 of 42 requests");
    expect(text).toContain("Thinking tokens 100K 83% of output, reported by 20 of 42 requests");
  });

  it("leaves unknown prices out of the cost total, with a note", () => {
    const text = textOf(body());
    expect(text).toContain("Known cost $3.25 some prices unknown");
    expect(text).toContain("12 requests with price unknown are not included in this total.");
  });

  it("shows price unknown and not reported in the breakdown", () => {
    const text = textOf(body({ initialGroupBy: "model" }));
    expect(text).toContain("mystery-1");
    expect(text).toContain("price unknown");
    const providers = textOf(body({ initialGroupBy: "provider" }));
    expect(providers).toMatch(/Mistral 10 100K not reported/);
  });

  it("names the no-employee row", () => {
    expect(textOf(body({ initialGroupBy: "employee" }))).toContain("No employee (owner or assistant)");
  });

  it("hides the company grouping when one company is chosen", () => {
    const html = body({ allCompanies: false });
    expect(html).not.toContain(">Company</button>");
    expect(html).toContain('aria-label="Token use by employee"');
  });

  it("lists suggestions computed from the data", () => {
    const text = textOf(body());
    expect(text).toContain("Ada's prompts are rarely cached");
    expect(text).toContain("Thinking tokens are 75% of o-think's cost");
    expect(text).toContain('Large tool outputs in run "Fix login bug"');
    expect(text).toContain("Cached tokens not reported by Mistral");
  });

  it("lists top consumers with unmeasured tool outputs marked", () => {
    const text = textOf(body());
    expect(text).toContain("Run Fix login bug");
    expect(text).toContain("30K (grep)");
    expect(text).toContain("Task Write README");
    expect(text).toContain("not measured");
  });

  it("labels savings as an estimate", () => {
    const text = textOf(body());
    expect(text).toContain("Estimated savings estimate");
    expect(text).toContain("Tokens saved (estimate)");
    expect(text).toContain("About 132K tokens and $0.03 not sent, by the context engine's estimate");
    expect(text).toContain("1 technique without a dollar estimate (price unknown)");
    expect(text.indexOf("Shorter tool outputs")).toBeLessThan(text.indexOf("Prompt caching"));
  });

  it("says when there is no savings report, without numbers", () => {
    const text = textOf(body({ savings: null }));
    expect(text).toContain("No savings report for this period yet.");
    expect(text).not.toContain("Tokens saved (estimate)");
  });

  it("shows a savings error without hiding usage", () => {
    const text = textOf(body({ savings: undefined, savingsError: new Error("context engine offline") }));
    expect(text).toContain("Could not load the savings report");
    expect(text).toContain("Breakdown");
  });
});

describe("TokenUsage in Polish", () => {
  afterEach(() => setLocale("en"));

  it("renders translated text with no missing keys", async () => {
    const en = textOf(body());
    await setLocale("pl");
    const pl = textOf(body());
    expect(pl).not.toEqual(en);
    expect(pl).toContain("Szacowane oszczędności");
    expect(pl).not.toMatch(/tokenUsage\.\w/);
  });
});
