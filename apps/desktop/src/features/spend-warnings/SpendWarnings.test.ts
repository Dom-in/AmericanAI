import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { budgetApi, type SpendWarning } from "@/lib/api-budget";
import { BUDGET_KEY } from "@/lib/budget";
import { SpendWarningRow, SpendWarnings } from "./SpendWarnings";
import { spendWarningKey, spendWarningText } from "./text";

const warning: SpendWarning = {
  cap: {
    id: "cap1",
    scope: { company: "c1", employee: null },
    period: "monthly",
    limit: { metric: "money", amount: { minor: 10_000, currency: "USD" } },
    updated_at: "2026-12-01T00:00:00Z",
    updated_by: "owner",
  },
  span: { start: "2026-12-01T00:00:00Z", end: "2027-01-01T00:00:00Z" },
  threshold: 70,
  known_pct: 72,
  spent_micros: 72_000_000,
  cap_micros: 100_000_000,
  unpriced_requests: 0,
};

function render(node: ReactElement, data: [readonly unknown[], unknown][] = []): string {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  for (const [key, value] of data) client.setQueryData(key, value);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, node)));
}

describe("spend warning text", () => {
  it("says the known share, the period and the amounts", () => {
    const text = spendWarningText(warning, "Whole company");
    expect(text.headline).toBe("Whole company: 72% of the monthly limit is spent");
    expect(text.amounts).toContain("$72.00");
    expect(text.amounts).toContain("$100.00");
    expect(text.unknown).toBeNull();
  });

  it("says 'at least' and why when some use has no known price", () => {
    const text = spendWarningText({ ...warning, unpriced_requests: 3, cap: { ...warning.cap, period: "daily" } }, "Ada");
    expect(text.headline).toBe("Ada: at least 72% of the daily limit is spent");
    expect(text.unknown).toContain("no known price");
  });

  it("keys each threshold of each period apart", () => {
    expect(spendWarningKey(warning)).not.toBe(spendWarningKey({ ...warning, threshold: 85 }));
    expect(spendWarningKey(warning)).not.toBe(spendWarningKey({ ...warning, span: { ...warning.span, start: "2027-01-01T00:00:00Z" } }));
  });
});

describe("spend warnings panel", () => {
  beforeEach(() => invoke.mockReset());

  it("renders nothing without a warning", () => {
    expect(render(createElement(SpendWarnings, { companyId: "c1" }), [[[...BUDGET_KEY, "spend-warnings", "c1"], []]])).toBe("");
  });

  it("lists each warning with a way to close it and no limit change", () => {
    const html = render(createElement(SpendWarnings, { companyId: "c1", showLink: true }), [[[...BUDGET_KEY, "spend-warnings", "c1"], [warning, { ...warning, threshold: 85, known_pct: 90 }]]]);
    expect(html).toContain("Spending is close to a limit");
    expect(html).toContain("72% of the monthly limit");
    expect(html).toContain("90% of the monthly limit");
    expect(html).toContain("status-warn");
    expect(html).toContain("status-danger");
    expect(html.match(/Got it/g)).toHaveLength(2);
    expect(html).toContain('href="/budgets"');
    expect(html).not.toMatch(/raise/i);
  });

  it("row shows the unknown-price note", () => {
    const html = render(createElement(SpendWarningRow, { warning: { ...warning, unpriced_requests: 1 }, who: "Whole company", busy: false, onDismiss: () => {} }));
    expect(html).toContain("at least 72%");
    expect(html).toContain("no known price");
  });

  it("calls the backend with the cap, period start and threshold", async () => {
    invoke.mockResolvedValue(null);
    await budgetApi.dismissSpendWarning("cap1", "2026-12-01T00:00:00Z", 70);
    expect(invoke).toHaveBeenLastCalledWith("budget_dismiss_spend_warning", { capId: "cap1", periodStart: "2026-12-01T00:00:00Z", threshold: 70 });
    invoke.mockResolvedValue([]);
    await budgetApi.spendWarnings("c1");
    expect(invoke).toHaveBeenLastCalledWith("budget_spend_warnings", { companyId: "c1" });
  });
});
