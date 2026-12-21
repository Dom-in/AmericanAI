import { describe, expect, it } from "vitest";
import { CHAT_PATH, HUBS, NAV_AREAS, areaForPath, areasOfHub, hubIsPlanned, listedAreas, moreGroups, navBadges, railFor, type NavNeed } from "@/app/nav";
import { usesCode } from "@/app/navNeeds";
import paletteSource from "@/app/CommandPalette.tsx?raw";
import routesSource from "@/app/routes.tsx?raw";
import appSource from "@/app/App.tsx?raw";

const none = navBadges(undefined);
const nothing: ReadonlySet<NavNeed> = new Set();
const code: ReadonlySet<NavNeed> = new Set(["code"]);
const rail = (path: string, o: Partial<Parameters<typeof railFor>[0]> = {}) => railFor({ showAll: false, current: areaForPath(path), pinned: [], badges: none, ...o });
const keys = (items: { key: string }[]) => items.map((i) => i.key);

describe("the rail a new user sees", () => {
  it("has five buttons: Chat, Tasks, Marketplace, Activity and Settings", () => {
    const r = rail("/chat");
    expect(keys(r.main)).toEqual(["chat", "tasks", "hub-marketplace", "activity"]);
    expect(keys(r.foot)).toEqual(["settings"]);
    expect(r.extra).toEqual([]);
    expect(r.main.filter((i) => i.active).map((i) => i.key)).toEqual(["chat"]);
  });

  it("shows the open screen while it has no button of its own", () => {
    expect(rail("/budgets").extra).toMatchObject([{ key: "budgets", active: true }]);
    expect(rail("/marketplace/apps/github").extra).toEqual([]);
    expect(rail("/nowhere").extra).toEqual([]);
  });

  it("keeps the chat with a model under its old links and pins, beside the chat with employees", () => {
    expect(rail("/workspace/abc").extra).toMatchObject([{ key: "workspace", to: "/workspace", active: true }]);
    expect(moreGroups(nothing).find((g) => g.hub.id === "chat")?.areas.map((a) => a.id)).toEqual(["workspace", "communication"]);
    expect(rail("/chat", { showAll: true }).main[0]).toMatchObject({ key: "hub-chat", to: CHAT_PATH, active: true });
  });

  it("keeps the user's pins, in order and once each", () => {
    expect(keys(rail("/models", { pinned: ["models", "tasks", "gone", "reports"] }).extra)).toEqual(["models", "reports"]);
  });

  it("brings up Approvals by itself while something waits, with the real count", () => {
    const badges = navBadges({ working: 2, pending_approvals: 1, reviewing_tasks: 3 });
    expect(rail("/chat", { badges }).extra).toMatchObject([{ key: "reviews", badge: { count: 4, kind: "waiting" } }]);
    // Pinned as well: still one button.
    expect(keys(rail("/reviews", { badges, pinned: ["reviews"] }).extra)).toEqual(["reviews"]);
  });

  it("shows how many conversations are unread on Chat, also with every group on the rail", () => {
    const badges = navBadges(undefined, 3);
    expect(rail("/tasks", { badges }).main.find((i) => i.key === "chat")?.badge).toEqual({ count: 3, kind: "unread" });
    expect(rail("/tasks", { badges, showAll: true }).main.find((i) => i.key === "hub-chat")?.badge).toEqual({ count: 3, kind: "unread" });
    expect(navBadges(undefined, 0).size).toBe(0);
  });
});

describe("show all features", () => {
  it("puts every working group on the rail", () => {
    const r = rail("/budgets", { showAll: true });
    expect(keys(r.main)).toEqual(["hub-chat", "hub-home", "hub-company", "hub-work", "hub-resources", "hub-marketplace", "hub-insight"]);
    expect(keys(r.foot)).toEqual(["hub-system"]);
    expect(r.main.find((i) => i.active)?.key).toBe("hub-resources");
    expect(r.extra).toEqual([]);
  });
});

describe("More", () => {
  it("together with the rail reaches every screen, so nothing is removed", () => {
    const reachable = new Set([...moreGroups(code).flatMap((g) => g.areas.map((a) => a.id)), "chat", "tasks", "activity", "settings", ...areasOfHub("marketplace").map((a) => a.id)]);
    for (const a of NAV_AREAS) expect(reachable, a.id).toContain(a.id);
  });

  it("keeps screens that are not built under Coming later", () => {
    for (const a of NAV_AREAS) {
      if (a.status === "planned") expect(["later", "marketplace"]).toContain(a.hub);
      else expect(a.hub).not.toBe("later");
    }
    expect(hubIsPlanned("later")).toBe(true);
  });
});

describe("Repositories in the navigation", () => {
  const inMore = (has: ReadonlySet<NavNeed>, path = "/chat") => moreGroups(has, areaForPath(path)).flatMap((g) => g.areas.map((a) => a.id)).includes("repositories");
  const beside = (has: ReadonlySet<NavNeed>, path = "/tasks") => listedAreas(areasOfHub("work"), has, areaForPath(path)).map((a) => a.id).includes("repositories");
  const list = (n: number) => ({ data: Array.from({ length: n }), isError: false });
  const loading = { data: undefined, isError: false };
  const failed = { data: undefined, isError: true };

  it("is left out for a new user, with the work folders of repositories, and nothing else is", () => {
    expect(usesCode(list(0), list(0))).toBe(false);
    expect(inMore(nothing)).toBe(false);
    expect(beside(nothing)).toBe(false);
    const listed = listedAreas(NAV_AREAS, nothing);
    expect(NAV_AREAS.filter((x) => !listed.includes(x)).map((x) => x.id)).toEqual(["repositories", "development"]);
  });

  it("is there with a git account, with a repository alone, and with both", () => {
    // A local repository has no account; an account of another service counts like GitHub.
    for (const [accounts, repositories] of [[1, 0], [0, 1], [2, 3]] as const) expect(usesCode(list(accounts), list(repositories))).toBe(true);
    expect(inMore(code)).toBe(true);
    expect(beside(code)).toBe(true);
  });

  it("does not disappear when the question fails, and waits while it is open", () => {
    expect(usesCode(failed, list(0))).toBe(true);
    expect(usesCode(list(0), failed)).toBe(true);
    expect(usesCode(loading, list(0))).toBe(false);
    expect(usesCode(loading, list(1))).toBe(true);
  });

  it("stays reachable without either: by link, pin and Quick search", () => {
    expect(rail("/repositories").extra).toMatchObject([{ key: "repositories", active: true }]);
    expect(rail("/chat", { pinned: ["repositories"] }).extra).toMatchObject([{ key: "repositories", to: "/repositories" }]);
    expect(beside(nothing, "/repositories")).toBe(true);
    expect(inMore(nothing, "/repositories")).toBe(true);
    // Quick search lists every area.
    expect(paletteSource).toContain("NAV_AREAS.map(");
  });
});

describe("routes", () => {
  it("has a route for every live area, under the paths links and pins already use", () => {
    for (const a of NAV_AREAS.filter((x) => x.status === "live")) {
      const path = a.path.startsWith("/marketplace/") ? "/marketplace/:tab" : a.path;
      expect(routesSource).toContain(`path: "${path}"`);
    }
    expect(areaForPath("/repositories")?.hub).toBe("work");
    expect(areaForPath("/skills")?.hub).toBe("resources");
  });

  it("opens the app in the chat; Home has its own page", () => {
    expect(areaForPath(CHAT_PATH)?.id).toBe("chat");
    expect(areaForPath(`${CHAT_PATH}/some-employee`)?.id).toBe("chat");
    expect(appSource).toContain('<Navigate to={CHAT_PATH} replace />');
    expect(areaForPath("/home")?.id).toBe("home");
    expect(areaForPath("/")).toBeUndefined();
  });
});

describe("live counts", () => {
  it("shows nothing before the counts load, and nothing for zero", () => {
    expect(none.size).toBe(0);
    expect(navBadges({ working: 0, pending_approvals: 0, reviewing_tasks: 0 }).size).toBe(0);
  });

  it("keeps working apart from waiting", () => {
    const b = navBadges({ working: 5, pending_approvals: 0, reviewing_tasks: 0 });
    expect(b.get("agents")).toEqual({ count: 5, kind: "working" });
    expect(b.has("reviews")).toBe(false);
  });
});

describe("names", () => {
  it("never calls the AI accounts screen Agents, in any language", async () => {
    const locales = import.meta.glob<{ default: Record<string, string> }>("./i18n/locales/*/nav.ts");
    expect(Object.keys(locales)).toHaveLength(8);
    for (const [file, load] of Object.entries(locales)) {
      const nav = (await load()).default;
      expect(nav["area.connections.label"], file).not.toBe(nav["area.marketplaceAgents.label"]);
      for (const hub of HUBS) expect(nav[`hub.${hub.id}.label`], `${file} ${hub.id}`).toBeTruthy();
      for (const a of NAV_AREAS) expect(nav[`area.${a.id}.label`], `${file} ${a.id}`).toBeTruthy();
    }
    const pl = (await locales["./i18n/locales/pl/nav.ts"]!()).default;
    expect(pl["area.connections.label"]).toBe("Konta AI");
  });
});
