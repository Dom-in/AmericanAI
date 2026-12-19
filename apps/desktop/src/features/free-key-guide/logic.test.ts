import { describe, expect, it } from "vitest";
import { FREE_KEY_PROVIDERS } from "./data";
import { INITIAL_STATE, canAdvance, cleanKey, entryProblems, findProvider, guideReducer, isOpenableUrl, keyProblem, newAccountFor, stepNumber } from "./logic";
import type { GuideAction, GuideState } from "./types";

const run = (actions: GuideAction[], from: GuideState = INITIAL_STATE) => actions.reduce(guideReducer, from);

describe("guideReducer", () => {
  it("needs a vendor before leaving the first step", () => {
    expect(canAdvance(INITIAL_STATE)).toBe(false);
    expect(run([{ type: "next" }]).step).toBe("choose");
    expect(run([{ type: "choose", provider: "gemini" }, { type: "next" }]).step).toBe("create");
  });

  it("needs the limits read before pasting", () => {
    const create = run([{ type: "choose", provider: "gemini" }, { type: "next" }]);
    expect(run([{ type: "next" }], create).step).toBe("create");
    const paste = run([{ type: "acknowledge", value: true }, { type: "next" }], create);
    expect(paste.step).toBe("paste");
    expect(run([{ type: "saved" }], paste).step).toBe("done");
  });

  it("records an opened page only on the create step", () => {
    expect(run([{ type: "opened" }]).opened).toBe(false);
    expect(run([{ type: "choose", provider: "gemini" }, { type: "next" }, { type: "opened" }]).opened).toBe(true);
  });

  it("starts the reading over when another vendor is chosen", () => {
    const s = run([{ type: "choose", provider: "gemini" }, { type: "next" }, { type: "acknowledge", value: true }, { type: "back" }, { type: "choose", provider: "open_router" }]);
    expect(s).toEqual({ step: "choose", provider: "open_router", opened: false, acknowledged: false });
  });

  it("goes back one step and ignores actions that do not fit", () => {
    const paste = run([{ type: "choose", provider: "gemini" }, { type: "next" }, { type: "acknowledge", value: true }, { type: "next" }]);
    expect(run([{ type: "back" }], paste).step).toBe("create");
    expect(run([{ type: "choose", provider: "open_router" }], paste).provider).toBe("gemini");
    expect(run([{ type: "saved" }]).step).toBe("choose");
    expect(run([{ type: "reset" }], paste)).toEqual(INITIAL_STATE);
  });

  it("numbers the three working steps", () => {
    expect([stepNumber("choose"), stepNumber("create"), stepNumber("paste"), stepNumber("done")]).toEqual([1, 2, 3, null]);
  });
});

describe("key checks", () => {
  it("cleans whitespace and quotes from a pasted key", () => {
    expect(cleanKey('  "abc123"\n')).toBe("abc123");
    expect(cleanKey("`k`")).toBe("k");
  });

  it("reports empty, spaced and URL pastes", () => {
    expect(keyProblem("  ")).toMatch(/Paste/);
    expect(keyProblem("ab cd")).toMatch(/spaces/);
    expect(keyProblem("https://example.com/key")).toMatch(/web address/);
    expect(keyProblem(" sk-or-v1-abc ")).toBeNull();
  });

  it("opens only https links", () => {
    expect(isOpenableUrl("https://aistudio.google.com/docs/api-key")).toBe(true);
    expect(isOpenableUrl("http://example.com")).toBe(false);
    expect(isOpenableUrl("javascript:alert(1)")).toBe(false);
    expect(isOpenableUrl("not a url")).toBe(false);
  });
});

describe("newAccountFor", () => {
  it("builds a NewAccount with only stored fields", () => {
    const p = findProvider(FREE_KEY_PROVIDERS, "gemini")!;
    expect(newAccountFor(p, "k")).toEqual({
      provider: "gemini",
      display_name: "Google AI Studio (Gemini API) (free key)",
      base_url: null,
      api_key: "k",
      account_group: null,
      priority: null,
      monthly_limit_usd: null,
    });
  });
});

describe("data", () => {
  it("has sourced, complete entries with unique kinds", () => {
    expect(FREE_KEY_PROVIDERS.length).toBeGreaterThan(0);
    for (const p of FREE_KEY_PROVIDERS) expect(entryProblems(p), p.kind).toEqual([]);
    const kinds = FREE_KEY_PROVIDERS.map((p) => p.kind);
    expect(new Set(kinds).size).toBe(kinds.length);
  });

  it("uses gateway ProviderKind names", () => {
    for (const p of FREE_KEY_PROVIDERS) expect(p.kind).toMatch(/^[a-z][a-z0-9_]*$/);
  });

  it("never promises a permanent free tier", () => {
    for (const p of FREE_KEY_PROVIDERS) expect(`${p.free_tier} ${p.caveat ?? ""}`).not.toMatch(/forever|always free|unlimited|permanent/i);
  });

  it("flags broken entries", () => {
    const p = { ...FREE_KEY_PROVIDERS[0]!, create_key_url: "http://x", checked: "18/12/2026", data_use: " " };
    expect(entryProblems(p)).toEqual(["create_key_url is not https", "checked is not YYYY-MM-DD", "data_use is empty"]);
  });
});
