import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MAX_TABS, drafts, keepOldFollowUps, stored, withDraft, withTab, withoutTab } from "./stored";

const memory = new Map<string, string>();
beforeEach(() => {
  memory.clear();
  vi.stubGlobal("window", { localStorage: { getItem: (k: string) => memory.get(k) ?? null, setItem: (k: string, v: string) => void memory.set(k, v), removeItem: (k: string) => void memory.delete(k) } });
});
afterEach(() => vi.unstubAllGlobals());

const numbers = (raw: unknown) => (Array.isArray(raw) && raw.every((x) => typeof x === "number") ? raw : null);

describe("stored", () => {
  it("remembers a value and tells listeners", () => {
    const s = stored<number[]>("n", [], numbers);
    const seen = vi.fn();
    s.subscribe(seen);
    s.set((n) => [...n, 1]);
    expect(seen).toHaveBeenCalledTimes(1);
    expect(stored<number[]>("n", [], numbers).get()).toEqual([1]);
  });
  it("starts clean when what is stored cannot be read", () => {
    memory.set("aai.chat.n", "{oops");
    expect(stored<number[]>("n", [7], numbers).get()).toEqual([7]);
    memory.set("aai.chat.n", '["a"]');
    expect(stored<number[]>("n", [7], numbers).get()).toEqual([7]);
  });
  it("still works when storage is blocked", () => {
    vi.stubGlobal("window", {
      get localStorage(): Storage {
        throw new Error("blocked");
      },
    });
    const s = stored<number[]>("n", [], numbers);
    s.set([2]);
    expect(s.get()).toEqual([2]);
  });
});

describe("drafts and tabs", () => {
  it("keeps one draft per conversation and forgets an empty one", () => {
    const one = withDraft({}, "a", "hello");
    expect(withDraft(one, "b", "x")).toEqual({ a: "hello", b: "x" });
    expect(withDraft(one, "a", "")).toEqual({});
  });
  it("opens a tab once and lets the oldest go when there are too many", () => {
    expect(withTab(["a", "b"], "a")).toEqual(["a", "b"]);
    const full = Array.from({ length: MAX_TABS }, (_, i) => String(i));
    expect(withTab(full, "new")).toEqual([...full.slice(1), "new"]);
  });
  it("shows the neighbour when the open tab closes", () => {
    expect(withoutTab(["a", "b", "c"], "b")).toEqual({ tabs: ["a", "c"], next: "c" });
    expect(withoutTab(["a", "b", "c"], "c")).toEqual({ tabs: ["a", "b"], next: "b" });
    expect(withoutTab(["a"], "a")).toEqual({ tabs: [], next: null });
  });
});

describe("keepOldFollowUps", () => {
  it("puts messages an earlier version kept back into the message box, once and unsent", () => {
    drafts.set({ a: "half written" });
    memory.set("aai.chat.follow-ups", JSON.stringify([{ id: "1", employeeId: "a", text: "first" }, { id: "2", employeeId: "b", text: "second" }, { id: "3", employeeId: "c" }]));
    keepOldFollowUps();
    expect(drafts.get()).toEqual({ a: "half written\n\nfirst", b: "second" });
    expect(memory.has("aai.chat.follow-ups")).toBe(false);
    keepOldFollowUps();
    expect(drafts.get()).toEqual({ a: "half written\n\nfirst", b: "second" });
  });
});
