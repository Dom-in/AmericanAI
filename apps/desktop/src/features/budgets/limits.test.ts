import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { CapReading, Incident } from "@/lib/api-budget";
import { BUDGET_KEY } from "@/lib/budget";
import { CapsPanel } from "./CapsPanel";
import { OpenIncidents } from "./IncidentsPanel";

const COMPANY = "c1";
const span = { start: "2026-12-01T00:00:00Z", end: "2027-01-01T00:00:00Z" };
const reading: CapReading = {
  cap: { id: "cap1", scope: { company: COMPANY, employee: null }, period: "monthly", limit: { metric: "money", amount: { minor: 5000, currency: "USD" } }, updated_at: span.start, updated_by: "owner" },
  span,
  cap_units: 50_000_000,
  recorded: 12_400_000,
  unknown_requests: 9,
  held: 0,
  held_unpriced: 0,
};
const warning = { id: "i1", scope: { company: COMPANY, employee: null }, kind: "warning", period: "daily", metric: "money", span, cap_amount: 500, currency: "USD", used_units: 4_100_000, opened_at: span.start, resolution: null, resolved_by: null, resolved_at: null, new_cap_amount: null, note: null } as Incident;

function render(node: ReactNode, data: [unknown[], unknown][]) {
  const client = new QueryClient();
  for (const [key, value] of data) client.setQueryData([...BUDGET_KEY, ...key], value);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, node));
}

describe("spending limits", () => {
  it("puts a waiting warning in view with its button, and shows nothing when none waits", () => {
    const panel = createElement(OpenIncidents, { companyId: COMPANY });
    const html = render(panel, [[["incidents", COMPANY, "open"], [warning]]]);
    expect(html).toContain("$4.10 of $5.00 used");
    expect(html).toContain("Decide");
    expect(render(panel, [[["incidents", COMPANY, "open"], []]])).toBe("");
  });

  it("says the use is a lower bound when some requests have no price", () => {
    const html = render(createElement(CapsPanel, { companyId: COMPANY }), [
      [["caps", COMPANY], [reading.cap]],
      [["status", COMPANY, null], [reading]],
    ]);
    expect(html).toContain("at least $12.40 of $50.00 used");
    expect(html).toContain("9 requests without a known price");
    expect(html).toContain("$50.00 a month");
  });

  it("offers one button when there is no limit yet", () => {
    const html = render(createElement(CapsPanel, { companyId: COMPANY }), [[["caps", COMPANY], []]]);
    expect(html.match(/<button/g)).toHaveLength(1);
    expect(html).toContain("No limits yet");
  });
});
