import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import type { AppCard } from "@/lib/api-apps";
import { appsApi } from "@/lib/api-apps";
import { chatApi, type ChatList, type ChatRow } from "@/lib/api-chat";
import { paletteKey } from "@/lib/palette";
import { skillMarketApi, type MarketItem } from "@/features/marketplace/skills/api";
import { appHits, chatHits, rankHits, skillHits, type QuickHit } from "./logic";
import { hitCommands } from "./useQuickSearch";
import source from "./useQuickSearch.ts?raw";

const row = (employee_id: string, name: string, title = "Engineer"): ChatRow =>
  ({ employee_id, name, title, department_id: null, retired: false, channel_id: null, last_message: null, unread: 0, activity: { presence: "idle", reason: null, run_id: null, task_id: null } }) as unknown as ChatRow;

/** What `team_chat_list` returns for someone who may see only Acme. */
const acmeOnly: ChatList = {
  unread: 0,
  companies: [{ id: "c-acme", name: "Acme", departments: [], employees: [row("e1", "Ada Lovelace", "Boss"), row("e2", "Grace Hopper")] }],
};

const app = (id: string, name: string, publisher = "Pub"): AppCard => ({ app: { id, name, publisher } }) as unknown as AppCard;
const skill = (key: string, name: string, skills: string[] = ["s"], agents: string[] = []): MarketItem => ({ key, name, publisher: "Pub", skills, agents }) as unknown as MarketItem;

const hit = (kind: QuickHit["kind"], title: string): QuickHit => ({ kind, id: `${kind}-${title}`, title, href: `/${kind}/${title}` });

describe("rankHits", () => {
  const hits = [hit("chat", "Mark Ops"), hit("chat", "Marta"), hit("chat", "Ann Marks"), hit("chat", "Maxwell Rook"), hit("app", "GitHub"), hit("skill", "Market research")];

  it("puts a name that starts with the text first, then a word start, then letters inside", () => {
    expect(rankHits(hits, "mar").map((h) => h.title)).toEqual(["Marta", "Mark Ops", "Ann Marks", "Maxwell Rook", "Market research"]);
  });

  it("keeps the kinds in their order and caps each kind", () => {
    const many = [...Array.from({ length: 8 }, (_, i) => hit("chat", `Sam ${i}`)), hit("app", "Sample app")];
    const out = rankHits(many, "sam", 5);
    expect(out.filter((h) => h.kind === "chat")).toHaveLength(5);
    expect(out.at(-1)?.title).toBe("Sample app");
  });

  it("matches scattered letters only from three characters", () => {
    expect(rankHits([hit("chat", "Maxwell Rook")], "mr")).toEqual([]);
    expect(rankHits([hit("chat", "Maxwell Rook")], "mxr").map((h) => h.title)).toEqual(["Maxwell Rook"]);
  });

  it("ignores case and accents and finds nothing for an empty or unmatched text", () => {
    expect(rankHits([hit("chat", "Zoë Ångström")], "ANGS").map((h) => h.title)).toEqual(["Zoë Ångström"]);
    expect(rankHits(hits, "   ")).toEqual([]);
    expect(rankHits(hits, "qqq")).toEqual([]);
  });
});

describe("hits from the loaded lists", () => {
  it("finds only people in the list the backend gave the signed-in person", () => {
    const found = rankHits(chatHits(acmeOnly), "ad");
    expect(found.map((h) => h.title)).toEqual(["Ada Lovelace"]);
    // Someone in a company this person may not see is not in their list, so is never found.
    expect(rankHits(chatHits(acmeOnly), "linus")).toEqual([]);
    expect(chatHits(undefined)).toEqual([]);
  });

  it("opens the chat with that person and names the company only when there are several", () => {
    expect(chatHits(acmeOnly)[0]).toMatchObject({ href: "/chat/e1", hint: "Boss" });
    const two: ChatList = { ...acmeOnly, companies: [...acmeOnly.companies, { id: "c-b", name: "Beta", departments: [], employees: [row("e3", "Linus")] }] };
    expect(chatHits(two).find((h) => h.title === "Linus")?.hint).toBe("Engineer · Beta");
  });

  it("turns apps and skills into Marketplace links, leaving agent-only packages to the Agents tab", () => {
    expect(appHits([app("github", "GitHub")])[0]).toMatchObject({ kind: "app", href: "/marketplace/apps/github", hint: "Pub" });
    const skills = skillHits([skill("pkg/a b", "Write docs"), skill("pkg/agents", "Team pack", [], ["ceo"])]);
    expect(skills.map((h) => h.href)).toEqual(["/marketplace/skills/pkg%2Fa%20b"]);
  });

  it("makes palette rows that only open a screen", () => {
    const go = vi.fn();
    const [cmd] = hitCommands(appHits([app("github", "GitHub")]), go);
    cmd!.run();
    expect(go).toHaveBeenCalledWith("/marketplace/apps/github");
  });
});

describe("where the data comes from", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("reads the lists through the commands that ask who is signed in", async () => {
    await chatApi.list();
    await appsApi.list();
    await skillMarketApi.marketplace();
    expect(invoke.mock.calls.map((c) => c[0])).toEqual(["team_chat_list", "apps_list", "skill_marketplace"]);
  });

  it("uses no other list than those (and the backend search, in features/search)", () => {
    const fns = [...source.matchAll(/queryFn:\s*([\w.]+)/g)].map((m) => m[1]);
    expect(fns).toEqual(["chatApi.list", "appsApi.list", "skillMarketApi.marketplace"]);
    expect(source).not.toMatch(/\bapi\.\w+|\bcall\(/);
  });
});

describe("palette keys", () => {
  const key = (k: string, mods: Partial<Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "shiftKey" | "altKey">> = {}) => paletteKey({ key: k, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...mods });

  it("moves with the arrows and opens with Enter", () => {
    expect(key("ArrowDown")).toEqual({ kind: "move", delta: 1 });
    expect(key("ArrowUp")).toEqual({ kind: "move", delta: -1 });
    expect(key("Enter")).toEqual({ kind: "run", index: null });
  });

  it("closes with Esc and with Ctrl+K", () => {
    expect(key("Escape")).toEqual({ kind: "close" });
    expect(key("k", { ctrlKey: true })).toEqual({ kind: "close" });
    expect(key("K", { metaKey: true })).toEqual({ kind: "close" });
  });

  it("opens the nth row with Ctrl+1..9 and switches scope with Tab", () => {
    expect(key("3", { ctrlKey: true })).toEqual({ kind: "run", index: 2 });
    expect(key("Tab")).toEqual({ kind: "scope" });
  });

  it("leaves typing, Shift+Tab, Shift+Enter and Alt combinations alone", () => {
    for (const k of ["a", "k", "3", " ", "Backspace"]) expect(key(k)).toBeNull();
    expect(key("Tab", { shiftKey: true })).toBeNull();
    expect(key("Enter", { shiftKey: true })).toBeNull();
    expect(key("ArrowDown", { altKey: true })).toBeNull();
    expect(key("0", { ctrlKey: true })).toBeNull();
  });
});
