import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { NOW, PAGE, STATUSES, pendingApi } from "./fixtures.test-data";
import { ModelCatalogBody } from "./ModelCatalog";
import { RefreshReport, refreshIssues } from "./RefreshReport";
import type { RefreshResult, SyncReport } from "./types";

const scope = { kind: "account" as const, id: "acc-2", provider: "groq" };
const report = (over: Partial<SyncReport>): SyncReport => ({ scope, listed: 3, added: [], refreshed: 3, returned: [], marked_unavailable: [], skipped: [], rejected_prices: [], ...over });
const RESULT: RefreshResult = {
  outcomes: [
    { scope, outcome: { outcome: "applied", ...report({ skipped: [{ model_id: "", reason: "empty model id" }, { model_id: "dup", reason: "duplicate id" }], rejected_prices: ["llama-x"] }) } },
    { scope: { kind: "account", id: "acc-3", provider: "open_ai" }, outcome: { outcome: "applied", ...report({}) } },
    { scope: { kind: "account", id: "acc-4", provider: "mistral" }, outcome: { outcome: "listing_failed", error: "401" } },
  ],
};
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

describe("refreshIssues", () => {
  it("keeps only applied listings that skipped a model or rejected a price", () => {
    const issues = refreshIssues(RESULT);
    expect(issues).toHaveLength(1);
    expect(issues[0]?.skipped).toHaveLength(2);
    expect(issues[0]?.rejectedPrices).toEqual(["llama-x"]);
    expect(refreshIssues(null)).toEqual([]);
    expect(refreshIssues({ outcomes: [RESULT.outcomes[1]!] })).toEqual([]);
  });
});

describe("RefreshReport", () => {
  const names = new Map([["acc-2", "Groq free key"]]);

  it("renders nothing when everything was stored", () => {
    expect(renderToStaticMarkup(createElement(RefreshReport, { result: { outcomes: [RESULT.outcomes[1]!] }, accountNames: names, onDismiss: () => {} }))).toBe("");
  });

  it("names the account, each skipped model with its reason and the rejected prices", () => {
    const out = text(renderToStaticMarkup(createElement(RefreshReport, { result: RESULT, accountNames: names, onDismiss: () => {} })));
    expect(out).toContain("Not everything from the last refresh was stored");
    expect(out).toContain("2 listed models were skipped.");
    expect(out).toContain("1 listed price was rejected");
    expect(out).toContain("Groq free key");
    expect(out).toContain("Skipped (no id): empty model id");
    expect(out).toContain("Skipped dup: duplicate id");
    expect(out).toContain("llama-x");
  });

  it("is shown in the catalogue after a refresh", () => {
    const html = renderToStaticMarkup(
      createElement(ModelCatalogBody, { api: pendingApi, now: () => NOW, pageSize: 50, initialPage: PAGE, initialStatuses: STATUSES, accounts: [], companies: null, initialRefresh: RESULT }),
    );
    expect(html).toContain("mc-refresh-report");
    expect(text(html)).toContain("Price rejected");
  });
});
