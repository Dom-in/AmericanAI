import { describe, expect, it } from "vitest";
import type { ConversationMessage, ConversationThread, ModelEntry } from "./api";
import { axisTicks, fillBuckets, labelIndices, niceMax } from "./chart";
import { failureCopy, isRetryable } from "./failures";
import { DEFAULT_MODEL_FILTER, filterModels, groupByAccount, isFree, isSelectable, parseOptionalNumber, parseStrengths, UNKNOWN_CAPABILITIES } from "./models";
import { RANGES, bucketLabels, rangeStart } from "./ranges";
import { applyTurnEvent } from "./turns";
import { areaForPath, NAV_AREAS, pinnedAreas, togglePinned } from "../app/nav";
import { matchesCombo } from "../app/shortcuts";
import { parseAppearance, resolveTheme } from "../app/appearance";

function model(over: Partial<ModelEntry> & { id: string }): ModelEntry {
  return {
    account_id: over.account_id ?? "acc-1",
    info: { model_id: over.id, display_name: over.id, context_window: null, max_output_tokens: null, capabilities: UNKNOWN_CAPABILITIES, pricing: null, size_bytes: null, details: null, ...over.info },
    overrides: { display_name: null, context_window: null, capabilities: null, pricing: null, disabled: false, strengths: [], tier: null, ...over.overrides },
    available: over.available ?? true,
    discovered_at: "2026-03-01T00:00:00Z",
    last_verified_at: null,
    account_name: over.account_name ?? "Main",
    provider: over.provider ?? "open_ai",
    provider_name: over.provider_name ?? "OpenAI",
    local: over.local ?? false,
    account_enabled: over.account_enabled ?? true,
  };
}

describe("model registry helpers", () => {
  const free = model({ id: "llama3", local: true, provider: "ollama", provider_name: "Ollama", account_id: "acc-2", account_name: "Ollama" });
  free.info.pricing = { input_per_mtok: 0, output_per_mtok: 0, source: "local" };
  const vision = model({ id: "gpt-vision" });
  vision.info.capabilities = { ...UNKNOWN_CAPABILITIES, vision: "yes", tools: "no" };
  const unknown = model({ id: "mystery" });
  const disabled = model({ id: "old" });
  disabled.overrides.disabled = true;
  const all = [free, vision, unknown, disabled];

  it("treats unknown pricing as not free and unknown capability as not matching", () => {
    expect(isFree(unknown)).toBe(false);
    expect(isFree(free)).toBe(true);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, freeOnly: true }).map((m) => m.info.model_id)).toEqual(["llama3"]);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, capability: "vision" }).map((m) => m.info.model_id)).toEqual(["gpt-vision"]);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, capability: "tools" })).toEqual([]);
  });

  it("filters by search terms, provider, locality and usability", () => {
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, search: "ollama llama" })).toEqual([free]);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, provider: "open_ai" })).toHaveLength(3);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, localOnly: true })).toEqual([free]);
    expect(filterModels(all, { ...DEFAULT_MODEL_FILTER, includeInactive: false })).not.toContain(disabled);
  });

  it("offers only listed, enabled models on enabled accounts", () => {
    expect(isSelectable(unknown)).toBe(true);
    expect(isSelectable(disabled)).toBe(false);
    expect(isSelectable(model({ id: "gone", available: false }))).toBe(false);
    expect(isSelectable(model({ id: "off", account_enabled: false }))).toBe(false);
  });

  it("groups by account preserving order", () => {
    expect(groupByAccount(all).map((g) => [g.accountName, g.models.length])).toEqual([
      ["Ollama", 1],
      ["Main", 3],
    ]);
  });

  it("parses form fields", () => {
    expect(parseStrengths(" Coding, rust ,coding,, ")).toEqual(["coding", "rust"]);
    expect(parseOptionalNumber("")).toBeNull();
    expect(parseOptionalNumber(" 2.5 ")).toBe(2.5);
    expect(parseOptionalNumber("-1")).toBe("invalid");
    expect(parseOptionalNumber("abc")).toBe("invalid");
  });
});

describe("chart maths", () => {
  it("rounds axis tops to readable values", () => {
    expect(niceMax(0)).toBe(1);
    expect(niceMax(7)).toBe(10);
    expect(niceMax(18)).toBe(20);
    expect(niceMax(230)).toBe(250);
    expect(niceMax(0.0031)).toBeCloseTo(0.005);
  });
  it("keeps count axes on whole numbers", () => {
    expect(niceMax(2, true)).toBe(4);
    expect(axisTicks(niceMax(2, true))).toEqual([0, 1, 2, 3, 4]);
    expect(niceMax(10, true)).toBe(20);
    expect(axisTicks(niceMax(37, true)).every(Number.isInteger)).toBe(true);
  });
  it("zero-fills buckets the backend omitted and thins axis labels", () => {
    const s = { requests: 3, failures: 0, input_tokens: 1, output_tokens: 1, known_cost_usd: 0, requests_with_unknown_cost: 0 };
    const filled = fillBuckets(["2026-03-09", "2026-03-10"], [{ bucket: "2026-03-10", summary: s }]);
    expect(filled.map((p) => p.summary.requests)).toEqual([0, 3]);
    expect(labelIndices(7, 10)).toEqual([0, 1, 2, 3, 4, 5, 6]);
    const thinned = labelIndices(30, 10);
    expect(thinned.length).toBeLessThanOrEqual(10);
    expect(thinned[thinned.length - 1]).toBe(29);
  });
  it("builds local-day ranges that end today", () => {
    const now = new Date(2026, 2, 10, 15, 30);
    const week = RANGES.find((r) => r.id === "7d")!;
    expect(bucketLabels(week, now)).toEqual(["2026-03-04", "2026-03-05", "2026-03-06", "2026-03-07", "2026-03-08", "2026-03-09", "2026-03-10"]);
    expect(new Date(rangeStart(7, now)).getTime()).toBe(new Date(2026, 2, 4).getTime());
    const today = RANGES.find((r) => r.id === "today")!;
    const hours = bucketLabels(today, now);
    expect(hours[0]).toBe("2026-03-10T00:00");
    expect(hours[hours.length - 1]).toBe("2026-03-10T15:00");
  });
});

describe("turn events applied to the thread cache", () => {
  const msg = (id: string, role: "user" | "assistant", error = false): ConversationMessage => ({
    id,
    conversation_id: "c",
    seq: 0,
    role,
    content: [{ type: "text", text: id }],
    created_at: "2026-03-10T00:00:00Z",
    reply: null,
    error: error ? { kind: "network", class: "transient", message: "x", retry_after_secs: null } : null,
  });
  const conversation = { id: "c", title: "t", system_prompt: null, account_id: null, model_id: null, created_at: "", updated_at: "", message_count: 0 };
  const thread: ConversationThread = { conversation, messages: [msg("u1", "user"), msg("a1", "assistant", true)] };

  it("appends the stored user message when a new turn starts", () => {
    const next = applyTurnEvent(thread, { type: "started", conversation, user_message: msg("u2", "user") });
    expect(next?.messages.map((m) => m.id)).toEqual(["u1", "a1", "u2"]);
  });
  it("drops the replies being regenerated, as the backend does", () => {
    const next = applyTurnEvent(thread, { type: "started", conversation, user_message: null });
    expect(next?.messages.map((m) => m.id)).toEqual(["u1"]);
  });
  it("appends the final message once and ignores deltas", () => {
    const done = applyTurnEvent(thread, { type: "completed", message: msg("a2", "assistant") });
    expect(done?.messages).toHaveLength(3);
    expect(applyTurnEvent(done, { type: "completed", message: msg("a2", "assistant") })?.messages).toHaveLength(3);
    expect(applyTurnEvent(thread, { type: "delta", text: "x" })).toBe(thread);
    expect(applyTurnEvent(undefined, { type: "delta", text: "x" })).toBeUndefined();
  });
});

describe("shell logic", () => {
  it("has all 45 areas with unique ids and paths", () => {
    expect(NAV_AREAS).toHaveLength(45);
    expect(new Set(NAV_AREAS.map((a) => a.id)).size).toBe(45);
    expect(new Set(NAV_AREAS.map((a) => a.path)).size).toBe(45);
    expect(NAV_AREAS.filter((a) => a.status === "live").map((a) => a.id)).toEqual(["home", "chat", "workspace", "assistant", "companies", "departments", "employees", "knowledge", "learned", "tasks", "board", "agents", "reviews", "projects", "planning", "outcomes", "workflows", "files", "undo", "communication", "connections", "resources", "budgets", "models", "modelCatalog", "providers", "local", "externalAgents", "mcp", "bridge", "repositories", "development", "testing", "skills", "marketplaceAgents", "marketplaceSkills", "marketplaceApps", "analytics", "reports", "activity", "audit", "settings", "backups", "permissions", "checkup"]);
  });
  it("maps locations to areas", () => {
    expect(areaForPath("/home")?.id).toBe("home");
    expect(areaForPath("/")).toBeUndefined(); // "/" only redirects to the chat
    expect(areaForPath("/chat/abc")?.id).toBe("chat");
    expect(areaForPath("/workspace/abc")?.id).toBe("workspace");
    expect(areaForPath("/nowhere")).toBeUndefined();
  });
  it("pins in order and ignores unknown ids", () => {
    expect(togglePinned(["models"], "connections")).toEqual(["models", "connections"]);
    expect(togglePinned(["models", "accounts"], "models")).toEqual(["accounts"]);
    expect(pinnedAreas(["connections", "removed-area", "home"]).map((a) => a.id)).toEqual(["connections", "home"]);
  });
  it("matches shortcuts exactly, including modifiers", () => {
    const key = (k: string, mods: Partial<{ ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean }> = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...mods });
    expect(matchesCombo("Ctrl+K", key("k", { ctrlKey: true }))).toBe(true);
    expect(matchesCombo("Ctrl+K", key("K", { ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(matchesCombo("Ctrl+Shift+E", key("E", { ctrlKey: true, shiftKey: true }))).toBe(true);
    expect(matchesCombo("Ctrl+,", key(",", { ctrlKey: true }))).toBe(true);
    expect(matchesCombo("Ctrl+K", key("k"))).toBe(false);
  });
  it("resolves appearance defensively", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("light", true)).toBe("light");
    expect(parseAppearance(null)).toEqual({ theme: "dark", accent: "orange" });
    expect(parseAppearance('{"theme":"light","accent":"teal"}')).toEqual({ theme: "light", accent: "teal" });
    expect(parseAppearance('{"theme":"neon","accent":"plaid"}')).toEqual({ theme: "dark", accent: "orange" });
    expect(parseAppearance("not json")).toEqual({ theme: "dark", accent: "orange" });
  });
  it("explains every failure kind and only retries transient ones blindly", () => {
    expect(failureCopy("rate_limited").title).toBe("Rate limited");
    expect(failureCopy("auth").advice).toMatch(/key/i);
    expect(failureCopy("something_new").title).toBe("Request failed");
    expect(isRetryable("transient")).toBe(true);
    expect(isRetryable("account_unavailable")).toBe(false);
  });
});

import { holdBackUnfinished, insideFence, splitBlocks } from "./stream";
import { errorReference, errorReport } from "./failures";
import { HUBS, areasOfHub, hubIsPlanned, hubLanding } from "../app/nav";

describe("splitBlocks", () => {
  it("splits at blank lines and keeps fenced code whole", () => {
    expect(splitBlocks("# Title\n\nFirst paragraph\nstill first\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\nLast")).toEqual(["# Title", "First paragraph\nstill first", "```ts\nconst a = 1;\n\nconst b = 2;\n```", "Last"]);
  });
  it("keeps an unclosed fence as one growing block", () => {
    expect(splitBlocks("Intro\n\n```\ncode\n\nmore")).toEqual(["Intro", "```\ncode\n\nmore"]);
  });
  it("keeps indented continuations with the list item above", () => {
    expect(splitBlocks("- item\n\n  continued\n\nnext")).toEqual(["- item\n\n  continued", "next"]);
  });
  it("does not split text that uses reference definitions", () => {
    const text = "See [the docs][d].\n\n[d]: https://example.com";
    expect(splitBlocks(text)).toEqual([text]);
  });
  it("leaves finished blocks unchanged as text is appended", () => {
    const before = splitBlocks("One\n\nTwo\n\nThr");
    const after = splitBlocks("One\n\nTwo\n\nThree and more");
    expect(after.slice(0, 2)).toEqual(before.slice(0, 2));
    expect(splitBlocks("")).toEqual([]);
  });
});

describe("holdBackUnfinished", () => {
  it("hides a half-typed link or image until it completes", () => {
    expect(holdBackUnfinished("See [the do")).toBe("See ");
    expect(holdBackUnfinished("See [the docs](https://exa")).toBe("See ");
    expect(holdBackUnfinished("Look ![alt](da")).toBe("Look ");
    expect(holdBackUnfinished("See [the docs](https://example.com) now")).toBe("See [the docs](https://example.com) now");
  });
  it("hides a dangling emphasis or code marker", () => {
    expect(holdBackUnfinished("This is **")).toBe("This is ");
    expect(holdBackUnfinished("Run `")).toBe("Run ");
    expect(holdBackUnfinished("2 * 3 = 6")).toBe("2 * 3 = 6");
  });
  it("never touches text inside an open code fence", () => {
    const text = "```js\nconst a = items[";
    expect(insideFence(text)).toBe(true);
    expect(holdBackUnfinished(text)).toBe(text);
    expect(insideFence("```\ncode\n```\nafter")).toBe(false);
  });
});

describe("error references", () => {
  it("joins the stable code and classification, never the message", () => {
    expect(errorReference("provider", "rate_limited")).toBe("provider/rate_limited");
    expect(errorReference("invalid", null)).toBe("invalid");
    expect(errorReference(undefined, undefined)).toBe("unclassified");
    expect(errorReport("invalid", "bad input", new Date("2026-01-02T03:04:05Z"))).toBe("AmericanAI error invalid\n2026-01-02T03:04:05.000Z\nbad input");
  });
});

describe("hubs", () => {
  it("places every area in exactly one hub on the rail", () => {
    const listed = HUBS.flatMap((h) => areasOfHub(h.id));
    expect(listed).toHaveLength(NAV_AREAS.length);
    expect(new Set(listed.map((a) => a.id)).size).toBe(NAV_AREAS.length);
    for (const hub of HUBS) expect(areasOfHub(hub.id).length).toBeGreaterThan(0);
  });
  it("lands on the last visited area, else the first built one", () => {
    expect(hubLanding("resources").status).toBe("live");
    expect(hubLanding("resources", "local").id).toBe("local");
    expect(hubLanding("resources", "not-an-area").status).toBe("live");
    expect(hubLanding("chat").id).toBe("chat");
  });
  it("marks a hub planned only when nothing in it is built", () => {
    expect(hubIsPlanned("chat")).toBe(false);
    for (const hub of HUBS) expect(hubIsPlanned(hub.id)).toBe(areasOfHub(hub.id).every((a) => a.status === "planned"));
  });
});
