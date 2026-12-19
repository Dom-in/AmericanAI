import { describe, expect, it } from "vitest";
import { AGENT_STATUSES, EMPLOYMENT_STATUSES, type EmployeeSummary, type EmploymentStatus, type OrgNode, type RunSummary } from "./api";
import { MAP_GROUP, MAP_GROUPS, MAP_SPACING, clampZoom, layoutTeamMap, mapGroup, statusWord } from "./teammap";

const person = (id: string): EmployeeSummary => ({ id, name: id, title: "t", role_kind: "specialist", status: "available", department_id: null, department_name: null, manager_id: null, avatar: "" });
const node = (id: string, reports: OrgNode[] = []): OrgNode => ({ employee: person(id), span: reports.reduce((n, r) => n + 1 + r.span, 0), reports });
const row = (status: EmploymentStatus, run: Partial<RunSummary> | null) => ({ employee: { status } as never, run: run as RunSummary | null });

describe("team map status groups", () => {
  it("maps every run status to one of five groups", () => {
    const groups = new Set(AGENT_STATUSES.map((s) => mapGroup(row("working", { status: s }))));
    expect([...groups].every((g) => MAP_GROUPS.includes(g))).toBe(true);
    expect(MAP_GROUPS).toHaveLength(5);
    for (const g of MAP_GROUPS) expect(MAP_GROUP[g].label).toBeTruthy();
  });

  it("puts approvals and pauses on the owner, failures on error", () => {
    expect(mapGroup(row("working", { status: "waiting_for_approval" }))).toBe("needs_you");
    expect(mapGroup(row("working", { status: "paused" }))).toBe("needs_you");
    expect(mapGroup(row("working", { status: "failed" }))).toBe("error");
    expect(mapGroup(row("working", { status: "blocked" }))).toBe("error");
    expect(mapGroup(row("working", { status: "coding" }))).toBe("working");
  });

  it("uses employment status only without a run", () => {
    expect(mapGroup(row("available", null))).toBe("ready");
    expect(mapGroup(row("suspended", null))).toBe("off");
    expect(statusWord(row("available", null))).toBe("Idle");
    expect(statusWord(row("on_break", null))).toBe("On break");
    expect(statusWord(row("available", { status: "waiting_for_approval" }))).toBe("Waiting for your approval");
    for (const s of EMPLOYMENT_STATUSES) expect(statusWord(row(s, null))).toBeTruthy();
  });
});

describe("team map layout", () => {
  // A chief executive, five heads and 21 staff: 27 people.
  const heads = [5, 4, 4, 4, 4].map((n, h) => node(`h${h}`, Array.from({ length: n }, (_, i) => node(`s${h}-${i}`))));
  const company = node("ceo", heads);

  it("puts the lead in the middle and the owner straight above", () => {
    const layout = layoutTeamMap([company]);
    expect(layout.centre).toEqual({ id: "ceo", x: 0, y: 0 });
    expect(layout.nodes).toHaveLength(27);
    expect(layout.owner.x).toBe(0);
    expect(layout.owner.y).toBeLessThan(Math.min(...layout.nodes.map((n) => n.y)));
    expect(layout.edges).toHaveLength(27);
  });

  it("keeps every two people apart", () => {
    const { nodes } = layoutTeamMap([company]);
    for (let i = 0; i < nodes.length; i++)
      for (let j = i + 1; j < nodes.length; j++) {
        const a = nodes[i]!;
        const b = nodes[j]!;
        expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThanOrEqual(MAP_SPACING - 2);
      }
  });

  it("places reports further out than their manager", () => {
    const { nodes } = layoutTeamMap([company]);
    const r = (id: string) => {
      const n = nodes.find((x) => x.id === id)!;
      return Math.hypot(n.x, n.y);
    };
    expect(r("s0-0")).toBeGreaterThan(r("h0"));
    expect(r("h0")).toBeGreaterThan(r("ceo"));
  });

  it("draws a company hub when several people report to nobody", () => {
    const layout = layoutTeamMap([node("a"), node("b")]);
    expect(layout.centre.id).toBeNull();
    expect(layout.nodes.map((n) => n.id)).toEqual(["a", "b"]);
    expect(layout.bounds.width).toBeGreaterThan(0);
  });

  it("clamps zoom", () => {
    expect(clampZoom(10)).toBe(3);
    expect(clampZoom(0.01)).toBe(0.25);
  });
});
