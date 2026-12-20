/** Layout primitives: ListRow, StatTile, Section, Panel variants, EmptyState hints, SplitView and Tooltip maths. */
import { createElement as h } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { List, ListRow } from "@/components/ListRow";
import { clampWidth, widthForKey } from "@/components/SplitView";
import { tooltipPosition } from "@/components/Tooltip";
import { Button, EmptyState, Panel, Section, StatTile } from "@/components/ui";

const html = (node: ReturnType<typeof h>) => renderToStaticMarkup(h(MemoryRouter, null, node));

describe("ListRow", () => {
  it("is a link with its actions beside it, never inside it", () => {
    const out = html(h(List, { label: "Tasks", children: h(ListRow, { title: "Fix login", meta: "Ada", to: "/tasks/1", actions: h(Button, { size: "sm" }, "Stop") }) }));
    expect(out).toContain('<ul class="list list-divided" aria-label="Tasks">');
    expect(out).toMatch(/<a [^>]*href="\/tasks\/1"[^>]*>.*Fix login.*<\/a><div class="list-row-actions"><button/);
    expect(out).not.toMatch(/<a [^>]*>[^]*<button[^]*<\/a>/);
  });

  it("selects with a pressed button and marks the selected row", () => {
    const out = html(h(ListRow, { title: "Run 1", onSelect: () => undefined, selected: true, tone: "warn" }));
    expect(out).toContain('aria-pressed="true"');
    expect(out).toContain("is-selected");
    expect(out).toContain("list-row-warn");
  });

  it("is plain text when it has neither a link nor a select action", () => {
    const out = html(h(ListRow, { title: "Read only" }));
    expect(out).not.toContain("<a ");
    expect(out).not.toContain("<button");
    expect(out).not.toContain("is-interactive");
  });
});

describe("StatTile", () => {
  it("says a missing figure is not recorded instead of showing a number", () => {
    const out = html(h(StatTile, { label: "Spend this month", value: null, to: "/budgets" }));
    expect(out).toContain("Not recorded");
    expect(out).toContain('href="/budgets"');
    expect(out).not.toMatch(/\$\d/);
  });

  it("shows a real figure with its tone", () => {
    const out = html(h(StatTile, { label: "Approvals waiting", value: 3, tone: "warn" }));
    expect(out).toContain('class="stat-value num tone-warn">3<');
    expect(out).not.toContain("<a ");
  });
});

describe("Section and Panel variants", () => {
  it("renders a heading with a count and no box", () => {
    const out = html(h(Section, { title: "Needs you", count: 2, children: "x" }));
    expect(out).toContain('<h2 class="section-title">Needs you<span class="section-count num">2</span></h2>');
  });

  it("keeps card as the default and adds plain and inset classes", () => {
    expect(html(h(Panel, { title: "A", children: "x" }))).toContain('class="panel"');
    expect(html(h(Panel, { title: "A", variant: "plain", children: "x" }))).toContain('class="panel panel-plain"');
    expect(html(h(Panel, { title: "A", variant: "inset", children: "x" }))).toContain('class="panel panel-inset"');
  });
});

describe("EmptyState", () => {
  it("teaches the key and links to more help when asked", () => {
    const out = html(h(EmptyState, { title: "No tasks yet", shortcut: { keys: "C", label: "to create a task" }, learnHref: "/onboarding" }));
    expect(out).toContain('<kbd class="kbd">C</kbd>');
    expect(out).toContain("to create a task");
    expect(out).toContain('href="/onboarding"');
    expect(out).toContain("Learn more");
  });

  it("renders as before without the new props", () => {
    expect(html(h(EmptyState, { title: "Empty" }))).toBe('<div class="empty"><h3 class="empty-title">Empty</h3></div>');
  });
});

describe("SplitView width", () => {
  it("clamps stored widths and ignores anything unreadable", () => {
    expect(clampWidth("500", 240, 640, 360)).toBe(500);
    expect(clampWidth("9000", 240, 640, 360)).toBe(640);
    expect(clampWidth(10, 240, 640, 360)).toBe(240);
    expect(clampWidth(null, 240, 640, 360)).toBe(360);
    expect(clampWidth("", 240, 640, 360)).toBe(360);
    expect(clampWidth("wide", 240, 640, 360)).toBe(360);
  });

  it("moves with the arrow keys and jumps with Home and End", () => {
    expect(widthForKey("ArrowLeft", 360, 240, 640)).toBe(344);
    expect(widthForKey("ArrowRight", 636, 240, 640)).toBe(640);
    expect(widthForKey("Home", 360, 240, 640)).toBe(240);
    expect(widthForKey("End", 360, 240, 640)).toBe(640);
    expect(widthForKey("Enter", 360, 240, 640)).toBeNull();
  });
});

describe("tooltip position", () => {
  const viewport = { width: 1000, height: 800 };
  const tip = { width: 100, height: 24 };
  const anchor = (top: number, left: number) => ({ top, left, right: left + 32, bottom: top + 32, width: 32, height: 32 });

  it("goes below, centred, by default", () => {
    expect(tooltipPosition(anchor(100, 300), tip, "bottom", viewport)).toEqual({ top: 138, left: 266 });
  });

  it("flips above when there is no room below, and stays inside the window", () => {
    expect(tooltipPosition(anchor(770, 980), tip, "bottom", viewport)).toEqual({ top: 740, left: 896 });
  });

  it("sits to the right of a rail button", () => {
    expect(tooltipPosition(anchor(100, 8), tip, "right", viewport)).toEqual({ top: 104, left: 46 });
  });
});
