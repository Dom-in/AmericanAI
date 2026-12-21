/**
 * Keyboard and screen-reader fixes (v0.1.2): focus rings that survive forced colours, a table
 * row that stays a row, a chart that is one Tab stop, a calendar without a broken grid, named
 * scroll regions and chat tabs whose close buttons say whose chat they close.
 * The test environment has no DOM, so roles and names are read from the rendered markup.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { MonthGrid } from "@/features/automations/ScheduleCalendar";
import { UsageChart } from "@/features/analytics/UsageChart";
import { ChatTabs } from "@/features/chat/ChatTabs";
import type { Person } from "@/features/chat/people";
import { CodeText } from "@/features/chat/rich/CodeCard";
import { ModelRow } from "@/features/models/ModelsPage";
import type { ModelEntry, UsagePoint } from "./api";
import { UNKNOWN_CAPABILITIES } from "./models";

const styles = import.meta.glob<string>("../**/*.css", { query: "?raw", import: "default", eager: true });

function render(node: ReactElement): string {
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, node)));
}

/** Every element with the given role (explicit, or implied by the tag), as its opening tag. */
function withRole(html: string, role: string): string[] {
  const implied: Record<string, string> = { button: "button", table: "table", row: "tr" };
  const tags = [...html.matchAll(/<([a-z]+)\b[^>]*>/g)];
  return tags.filter((m) => m[0].includes(`role="${role}"`) || (implied[role] === m[1] && !/role="/.test(m[0]))).map((m) => m[0]);
}
const nameOf = (tag: string) => /aria-label="([^"]*)"/.exec(tag)?.[1] ?? null;

describe("focus rings", () => {
  it("are never an outline built from --focus-ring, which is a box-shadow and so draws nothing", () => {
    expect(Object.keys(styles).length).toBeGreaterThan(10);
    for (const [file, css] of Object.entries(styles)) {
      const bad = [...css.matchAll(/outline(?:-color)?\s*:[^;]*var\(--focus-ring\)/g)].map((m) => m[0]);
      expect(bad, file).toEqual([]);
    }
  });
});

describe("models table", () => {
  const model: ModelEntry = {
    account_id: "acc-1",
    info: { model_id: "gpt-x", display_name: "GPT X", context_window: null, max_output_tokens: null, capabilities: UNKNOWN_CAPABILITIES, pricing: null, size_bytes: null, details: null },
    overrides: { display_name: null, context_window: null, capabilities: null, pricing: null, disabled: false, strengths: [], tier: null },
    available: true,
    discovered_at: "2026-03-01T00:00:00Z",
    last_verified_at: null,
    account_name: "Main",
    provider: "open_ai",
    provider_name: "OpenAI",
    local: false,
    account_enabled: true,
  };

  it("keeps the row a row and opens the details from a named button", () => {
    const html = render(createElement("table", null, createElement("tbody", null, createElement(ModelRow, { model, index: 0, onOpen: () => {} }))));
    const rows = withRole(html, "row");
    expect(rows).toHaveLength(1);
    expect(rows[0]).not.toContain("tabindex");
    const buttons = withRole(html, "button");
    expect(buttons).toHaveLength(1);
    expect(nameOf(buttons[0]!)).toContain("GPT X");
  });
});

describe("usage chart", () => {
  const point = (bucket: string, requests: number): UsagePoint => ({ bucket, summary: { requests, failures: 0, input_tokens: 0, output_tokens: 0, known_cost_usd: 0, requests_with_unknown_cost: 0 } });

  it("is one Tab stop on the newest bar, in a named list", () => {
    const html = render(createElement(UsageChart, { points: [point("2026-12-19", 3), point("2026-12-20", 5), point("2026-12-21", 1)], metric: "requests" }));
    const list = withRole(html, "list");
    expect(list).toHaveLength(1);
    expect(nameOf(list[0]!)).toBeTruthy();
    const bars = withRole(html, "listitem");
    expect(bars).toHaveLength(3);
    expect(bars.map((b) => /tabindex="(-?\d)"/.exec(b)?.[1])).toEqual(["-1", "-1", "0"]);
    for (const b of bars) expect(nameOf(b)).toMatch(/: 1|: 3|: 5/);
  });
});

describe("schedule calendar month", () => {
  it("uses no grid roles and names each day in full, marking today", () => {
    const days = [new Date(2026, 11, 21), new Date(2026, 11, 22)];
    const html = render(createElement(MonthGrid, { days, byDay: new Map(), schedules: [], today: "2026-12-21" }));
    expect(html).not.toMatch(/role="(grid|gridcell|columnheader|row)"/);
    const groups = withRole(html, "group");
    expect(groups).toHaveLength(3);
    const dayNames = groups.slice(1).map(nameOf);
    expect(dayNames[0]).toMatch(/21/);
    expect(dayNames[0]).not.toBe("21");
    expect(groups[1]).toContain('aria-current="date"');
    expect(groups[2]).not.toContain("aria-current");
  });
});

describe("scrollable code", () => {
  it("is a named region, so the Tab stop it gets is announced", () => {
    const html = renderToStaticMarkup(createElement(CodeText, { code: "let a = 1;" }));
    const regions = withRole(html, "region");
    expect(regions).toHaveLength(1);
    expect(regions[0]).toContain('tabindex="0"');
    expect(nameOf(regions[0]!)).toBe("Code");
  });
});

describe("chat tabs", () => {
  const person = (id: string, name: string): Person => ({
    employee_id: id,
    name,
    title: "Writer",
    department_id: null,
    retired: false,
    archived: false,
    channel_id: null,
    last_message: null,
    unread: 0,
    activity: { presence: "idle", reason: null, run_id: null, task_id: null },
    companyId: "c1",
    companyName: "Acme",
    teamName: null,
  });

  it("names each close button after its person and marks the tab for focus after a close", () => {
    const html = render(createElement(ChatTabs, { tabs: [person("e1", "Ada"), person("e2", "Linus")], activeId: "e1", onClose: () => {}, onNew: () => {}, peopleHidden: false, onShowPeople: () => {} }));
    const names = withRole(html, "button").map(nameOf);
    expect(names.filter((n) => n?.includes("Ada"))).toHaveLength(1);
    expect(names.filter((n) => n?.includes("Linus"))).toHaveLength(1);
    expect(html).toContain('data-tab="e1"');
    expect(html).toContain('data-tab="e2"');
    expect(html).toMatch(/aria-current="page"[^>]*>|<a[^>]*aria-current="page"/);
  });
});
