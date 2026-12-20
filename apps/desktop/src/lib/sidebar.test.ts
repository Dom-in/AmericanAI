import { describe, expect, it } from "vitest";
import { HUBS, NAV_AREAS, areaForPath, areasOfHub, hubIsOpen, hubIsPlanned, hubWaiting, navBadges } from "@/app/nav";
import routesSource from "@/app/routes.tsx?raw";

describe("sidebar hubs", () => {
  it("keeps the list short: seven working hubs, then Coming later and Settings", () => {
    expect(HUBS.map((h) => h.id)).toEqual(["home", "company", "work", "chat", "resources", "marketplace", "insight", "later", "system"]);
  });

  it("puts areas with no screen under Coming later, except the planned Marketplace tab", () => {
    for (const area of NAV_AREAS) {
      if (area.status === "planned") expect(["later", "marketplace"]).toContain(area.hub);
      else expect(area.hub).not.toBe("later");
    }
    expect(hubIsPlanned("later")).toBe(true);
    expect(areasOfHub("marketplace").map((a) => a.id)).toContain("marketplaceAgents");
  });

  it("keeps every area id and path, so links and pins made before the regroup still work", () => {
    for (const id of ["repositories", "skills", "knowledge", "development", "testing", "communication", "bridge"]) {
      expect(NAV_AREAS.find((a) => a.id === id)).toBeDefined();
    }
    expect(areaForPath("/repositories")?.hub).toBe("work");
    expect(areaForPath("/skills")?.hub).toBe("resources");
    for (const area of NAV_AREAS.filter((a) => a.status === "live")) {
      // Marketplace tabs share one route with a :tab parameter.
      const path = area.path.startsWith("/marketplace/") ? "/marketplace/:tab" : area.path;
      expect(routesSource).toContain(`path: "${path}"`);
    }
  });
});

describe("sidebar counts", () => {
  it("shows nothing before the counts load, and nothing for zero", () => {
    expect(navBadges(undefined).size).toBe(0);
    expect(navBadges({ working: 0, pending_approvals: 0, reviewing_tasks: 0 }).size).toBe(0);
  });

  it("counts approvals and tasks in review as waiting on Reviews, and runs as working", () => {
    const b = navBadges({ working: 2, pending_approvals: 1, reviewing_tasks: 3 });
    expect(b.get("reviews")).toEqual({ count: 4, kind: "waiting" });
    expect(b.get("agents")).toEqual({ count: 2, kind: "working" });
    expect(hubWaiting("work", b)).toBe(4);
    expect(hubWaiting("company", b)).toBe(0);
  });

  it("does not add working runs to what waits for the user", () => {
    expect(hubWaiting("work", navBadges({ working: 5, pending_approvals: 0, reviewing_tasks: 0 }))).toBe(0);
  });
});

describe("sidebar sections", () => {
  it("opens the current hub unless the user closed it, and remembers others the user opened", () => {
    expect(hubIsOpen("work", "work", {})).toBe(true);
    expect(hubIsOpen("company", "work", {})).toBe(false);
    expect(hubIsOpen("work", "work", { work: false })).toBe(false);
    expect(hubIsOpen("company", "work", { company: true })).toBe(true);
  });
});
