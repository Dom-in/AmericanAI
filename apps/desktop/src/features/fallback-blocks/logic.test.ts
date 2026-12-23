import { describe, expect, it } from "vitest";
import { CHAIN, ELIGIBLE, MODELS, T2_INELIGIBLE, tryStep } from "./fixtures.test-data";
import {
  KEYBOARD_HINTS,
  SEVERITY_LABEL,
  keyboardHintText,
  removedMessage,
  chainChange,
  accountsFor,
  addCondition,
  belowMinimum,
  canRedo,
  canUndo,
  carryVerdicts,
  chainKey,
  conditionForFailureKind,
  createHistory,
  describeStep,
  diffChains,
  diffHasChanges,
  dropTarget,
  findOption,
  formatSeconds,
  groupPalette,
  identityKey,
  insertStep,
  insertionIndex,
  moveStep,
  normaliseConditions,
  normaliseSteps,
  pushHistory,
  redo,
  removeCondition,
  removeStep,
  saveReadiness,
  warnedSteps,
  sameTarget,
  targetAccountLabel,
  tierFromRating,
  tierOf,
  tryFromOption,
  undo,
  updateStep,
  validateChain,
} from "./logic";
import type { ChainStep } from "./types";

const ids = (steps: readonly ChainStep[]) => steps.map((s) => s.id);
const messages = (steps: readonly ChainStep[], report = ELIGIBLE) => validateChain(steps, MODELS, report).map((i) => `${i.severity}:${i.stepId ?? "-"}:${i.message}`);

describe("accessibility text", () => {
  it("spells out the keyboard model in one sentence, from the same list as the hint line", () => {
    const text = keyboardHintText();
    expect(text).toBe("↑ or ↓: select a block, Alt+↑ or Alt+↓: move it, Delete: remove it, A: add a block, Ctrl+Z: undo");
    for (const h of KEYBOARD_HINTS) expect(text).toContain(h.action);
  });

  it("says how to undo an immediate removal", () => {
    expect(removedMessage("Try Big Model")).toBe("Try Big Model removed. Press Ctrl+Z to undo.");
  });

  it("gives errors and warnings different spoken prefixes", () => {
    expect(SEVERITY_LABEL.error).toBe("Error");
    expect(SEVERITY_LABEL.warning).toBe("Warning");
  });
});

describe("labels and mapping", () => {
  it("maps registry ratings to tiers", () => {
    expect([5, 4, 3, 2, 1, 0, null].map((n) => tierFromRating(n))).toEqual(["frontier", "strong", "standard", "light", "light", "unrated", "unrated"]);
    expect(tierFromRating(Number.NaN)).toBe("unrated");
  });

  it("maps classified failures to conditions", () => {
    expect(conditionForFailureKind("quota_exhausted")).toBe("out_of_credits");
    expect(conditionForFailureKind("auth")).toBe("sign_in");
    expect(conditionForFailureKind("missing_credential")).toBe("sign_in");
    expect(conditionForFailureKind("timeout")).toBe("network");
    expect(conditionForFailureKind("model_not_found")).toBe("model_unavailable");
    expect(conditionForFailureKind("server")).toBe("server_error");
    // The backend maps no failure kind for "no route" (CHAIN_FORMAT.md); it is not a usage limit.
    expect(conditionForFailureKind("no_route")).toBeNull();
    expect(conditionForFailureKind("invalid_request")).toBeNull();
  });

  it("formats waits", () => {
    expect(formatSeconds(45)).toBe("45 s");
    expect(formatSeconds(120)).toBe("2 min");
    expect(formatSeconds(90)).toBe("1 min 30 s");
  });

  it("describes steps in words", () => {
    expect(describeStep(CHAIN[0]!, MODELS)).toBe("Try Big One, Any Anthropic account");
    expect(describeStep(CHAIN[1]!, MODELS)).toBe("Wait 30 s");
    expect(describeStep(CHAIN[2]!, MODELS)).toBe("Try Small One, Work key");
    expect(describeStep(CHAIN[3]!, MODELS)).toBe("Ask me");
  });
});

describe("targets", () => {
  it("finds options and the best tier for a provider-wide target", () => {
    const t = { kind: "provider" as const, provider: "anthropic", model_id: "big-1" };
    expect(findOption(MODELS, t)?.account_id).toBe("acc-a1");
    expect(tierOf(MODELS, t)).toBe("frontier");
    expect(tierOf(MODELS, { kind: "account", account_id: "acc-a2", model_id: "big-1" })).toBe("strong");
    expect(tierOf(MODELS, { kind: "account", account_id: "gone", model_id: "big-1" })).toBeNull();
  });

  it("lists the accounts that offer the same model", () => {
    expect(accountsFor(MODELS, { kind: "provider", provider: "anthropic", model_id: "big-1" }).map((m) => m.account_id)).toEqual(["acc-a1", "acc-a2"]);
    expect(accountsFor(MODELS, { kind: "local", account_id: "acc-l1", model_id: "tiny-3" }).map((m) => m.account_id)).toEqual(["acc-l1"]);
    expect(accountsFor(MODELS, { kind: "account", account_id: "gone", model_id: "x" })).toEqual([]);
  });

  it("labels accounts", () => {
    expect(targetAccountLabel(MODELS, { kind: "local", account_id: "acc-l1", model_id: "tiny-3" })).toBe("On this computer, This PC");
    expect(targetAccountLabel(MODELS, { kind: "account", account_id: "gone", model_id: "x" })).toBe("Account not found");
  });

  it("makes Try blocks from palette choices, local ones as the local variant", () => {
    const remote = tryFromOption(MODELS[0]!, false, "n1");
    expect(remote.target).toEqual({ kind: "provider", provider: "anthropic", model_id: "big-1" });
    expect(remote.on_failure).toEqual(["any"]);
    expect(tryFromOption(MODELS[0]!, true, "n2").target).toEqual({ kind: "account", account_id: "acc-a1", model_id: "big-1" });
    expect(tryFromOption(MODELS[4]!, false, "n3").target).toEqual({ kind: "local", account_id: "acc-l1", model_id: "tiny-3" });
  });

  it("compares targets", () => {
    expect(sameTarget({ kind: "provider", provider: "a", model_id: "m" }, { kind: "provider", provider: "a", model_id: "m" })).toBe(true);
    expect(sameTarget({ kind: "provider", provider: "a", model_id: "m" }, { kind: "account", account_id: "a", model_id: "m" })).toBe(false);
    expect(sameTarget({ kind: "account", account_id: "x", model_id: "m" }, { kind: "account", account_id: "y", model_id: "m" })).toBe(false);
  });
});

describe("normalising", () => {
  it("orders and deduplicates conditions", () => {
    expect(normaliseConditions(["any", "network", "rate_limited", "network"])).toEqual(["rate_limited", "network", "any"]);
  });

  it("replaces empty and duplicate ids", () => {
    let n = 0;
    const out = normaliseSteps([tryStep("a"), tryStep("a"), { id: "", type: "stop" }], () => `new-${++n}`);
    expect(ids(out)).toEqual(["a", "new-1", "new-2"]);
  });
});

describe("validateChain", () => {
  it("accepts a sound chain", () => {
    expect(validateChain(CHAIN, MODELS, ELIGIBLE).filter((i) => i.severity === "error")).toEqual([]);
  });

  it("requires a Try block and an end", () => {
    expect(messages([])).toEqual(["error:-:Add at least one Try block."]);
    expect(messages([tryStep("t1")])).toContain("error:-:End the chain with Ask me or Stop.");
  });

  it("keeps end blocks last", () => {
    const m = messages([{ id: "e0", type: "stop" }, tryStep("t1"), { id: "e1", type: "ask_owner" }]);
    expect(m).toContain("error:e0:Stop ends the chain, so it must be the last block.");
  });

  it("checks waits", () => {
    expect(messages([{ id: "w", type: "wait", seconds: 10 }, tryStep("t1"), { id: "e", type: "stop" }])).toContain("error:w:A wait needs a Try block before it.");
    expect(messages([tryStep("t1"), { id: "w", type: "wait", seconds: 0 }, tryStep("t2"), { id: "e", type: "stop" }], { minimum_tier: null, steps: {} })).toContain("error:w:Wait between 1 second and 60 min.");
    expect(messages([tryStep("t1"), { id: "w", type: "wait", seconds: 5 }, { id: "e", type: "stop" }])).toContain("warning:w:Nothing is tried after this wait, so it only delays the end.");
    const twoWaits = messages([tryStep("t1"), { id: "w1", type: "wait", seconds: 5 }, { id: "w2", type: "wait", seconds: 5 }, tryStep("t2"), { id: "e", type: "stop" }]);
    expect(twoWaits).toContain("warning:w2:Two waits in a row; one longer wait does the same.");
  });

  it("checks attempts", () => {
    for (const bad of [0, 6, 1.5, Number.NaN]) {
      expect(messages([tryStep("t1", { max_attempts: bad }), { id: "e", type: "stop" }])).toContain("error:t1:Attempts must be a whole number from 1 to 5.");
    }
  });

  it("requires conditions when another Try follows, even across a wait", () => {
    const steps: ChainStep[] = [tryStep("t1", { on_failure: [] }), { id: "w", type: "wait", seconds: 5 }, tryStep("t2", { target: { kind: "account", account_id: "acc-a1", model_id: "small-1" } }), { id: "e", type: "stop" }];
    expect(messages(steps)).toContain("error:t1:Choose which problems move on to the next block.");
    // The last Try may have none: every problem goes to the end anyway.
    expect(messages([tryStep("t1", { on_failure: [] }), { id: "e", type: "stop" }]).filter((m) => m.startsWith("error"))).toEqual([]);
  });

  it("warns about redundant conditions", () => {
    expect(messages([tryStep("t1", { on_failure: ["rate_limited", "any"] }), { id: "e", type: "stop" }])).toContain("warning:t1:Any problem already covers the other conditions.");
  });

  it("rejects a repeated block anywhere in the chain, as the backend does", () => {
    expect(messages([tryStep("t1"), tryStep("t2"), { id: "e", type: "stop" }])).toContain("error:t2:Same model and account as block 1; raise its attempts instead.");
    const small = { kind: "account", account_id: "acc-a1", model_id: "small-1" } as const;
    const apart = messages([tryStep("t1", { target: small }), { id: "w", type: "wait", seconds: 5 }, tryStep("t2"), tryStep("t3", { target: small }), { id: "e", type: "stop" }]);
    expect(apart).toContain("error:t3:Same model and account as block 1; raise its attempts instead.");
    // A different account for the same model is not a repeat.
    const otherAccount = messages([tryStep("t1", { target: { kind: "account", account_id: "acc-a1", model_id: "big-1" } }), tryStep("t2", { target: { kind: "account", account_id: "acc-a2", model_id: "big-1" } }), { id: "e", type: "stop" }]);
    expect(otherAccount.filter((m) => m.startsWith("error"))).toEqual([]);
  });

  it("rejects an account block that loops back to an earlier any-account block", () => {
    const loop = messages([tryStep("t1"), tryStep("t2", { target: { kind: "account", account_id: "acc-a2", model_id: "big-1" } }), { id: "e", type: "stop" }]);
    expect(loop).toContain("error:t2:Loops back: block 1 already tries this model on any Anthropic account.");
    // The account first, then any account: allowed.
    const ok = messages([tryStep("t1", { target: { kind: "account", account_id: "acc-a2", model_id: "big-1" } }), tryStep("t2"), { id: "e", type: "stop" }]);
    expect(ok.filter((m) => m.startsWith("error"))).toEqual([]);
    // A local model is never reached through an any-account block, so it does not loop.
    const local = messages([tryStep("t1", { target: { kind: "provider", provider: "ollama", model_id: "tiny-3" } }), tryStep("t2", { target: { kind: "local", account_id: "acc-l1", model_id: "tiny-3" } }), { id: "e", type: "stop" }]);
    expect(local.some((m) => m.startsWith("error:t2:Loops back"))).toBe(false);
  });

  it("rejects a local block on an account that is not on this computer", () => {
    const m = messages([tryStep("t1", { target: { kind: "local", account_id: "acc-a1", model_id: "big-1" } }), { id: "e", type: "stop" }]);
    expect(m).toContain("error:t1:This account is not on this computer; use a normal Try block.");
    const fine = messages([tryStep("t1", { target: { kind: "local", account_id: "acc-l1", model_id: "tiny-3" } }), { id: "e", type: "stop" }]);
    expect(fine.filter((x) => x.startsWith("error"))).toEqual([]);
  });

  it("flags models that left the list, and unavailable ones", () => {
    const gone = tryStep("t1", { target: { kind: "account", account_id: "acc-x", model_id: "nope" } });
    expect(messages([gone, { id: "e", type: "stop" }])[0]).toMatch(/^error:t1:This model or account is not in your model list/);
    const off = tryStep("t1", { target: { kind: "provider", provider: "open_ai", model_id: "mid-2" } });
    expect(messages([off, { id: "e", type: "stop" }])[0]).toMatch(/^warning:t1:Not available right now/);
  });

  it("turns ineligible blocks into errors with the backend's reason", () => {
    expect(messages(CHAIN, T2_INELIGIBLE)).toContain("error:t2:A CEO needs a Strong or Frontier model; Small One is Light.");
    expect(messages(CHAIN, { minimum_tier: null, steps: { t2: { owner_choice: false, eligible: false, reason: null } } })).toContain("error:t2:Not allowed for this employee's role.");
  });

  it("turns blocks only advice is against into warnings the owner may keep", () => {
    const advice = { ...T2_INELIGIBLE, steps: { ...T2_INELIGIBLE.steps, t2: { ...T2_INELIGIBLE.steps.t2!, advice: true } } };
    const said = messages(CHAIN, advice);
    expect(said).toContain("warning:t2:May not work well: A CEO needs a Strong or Frontier model; Small One is Light.");
    expect(said.some((m) => m.startsWith("error:t2"))).toBe(false);
    expect(saveReadiness(CHAIN, validateChain(CHAIN, MODELS, advice), advice, true)).toEqual({ ok: true });
    expect(warnedSteps(CHAIN, advice, MODELS)).toEqual([{ id: "t2", name: expect.any(String), warning: expect.stringContaining("Small One is Light") }]);
    // Without advice it stays an error, and nothing asks for confirmation.
    expect(warnedSteps(CHAIN, T2_INELIGIBLE)).toEqual([]);
    expect(warnedSteps(CHAIN, null)).toEqual([]);
  });

  it("keeps the accepted warnings listed for a model allowed by the owner's choice", () => {
    const chosen = { ...T2_INELIGIBLE, steps: { ...T2_INELIGIBLE.steps, t2: { ...T2_INELIGIBLE.steps.t2!, eligible: true, owner_choice: true } } };
    const said = messages(CHAIN, chosen);
    expect(said).toContain("warning:t2:May not work well: A CEO needs a Strong or Frontier model; Small One is Light.");
    // Already chosen: saving does not ask again.
    expect(warnedSteps(CHAIN, chosen, MODELS)).toEqual([]);
  });

  it("limits the chain length", () => {
    const many: ChainStep[] = Array.from({ length: 21 }, (_, i) => tryStep(`t${i}`, { max_attempts: (i % 5) + 1 }));
    expect(messages(many, { minimum_tier: null, steps: {} })).toContain("error:-:A chain can have at most 20 blocks.");
  });
});

describe("saveReadiness", () => {
  const issues = (report = ELIGIBLE) => validateChain(CHAIN, MODELS, report);

  it("is ready with no errors and a fresh, complete report", () => {
    expect(saveReadiness(CHAIN, issues(), ELIGIBLE, true)).toEqual({ ok: true });
  });

  it("blocks on errors, including ineligible blocks", () => {
    expect(saveReadiness(CHAIN, issues(T2_INELIGIBLE), T2_INELIGIBLE, true)).toEqual({ ok: false, reason: "Fix 1 problem before saving." });
  });

  it("blocks while the report is missing, stale or incomplete", () => {
    expect(saveReadiness(CHAIN, issues(), null, false).ok).toBe(false);
    expect(saveReadiness(CHAIN, issues(), ELIGIBLE, false).ok).toBe(false);
    const partial = { minimum_tier: null, steps: { t1: { owner_choice: false, eligible: true, reason: null } } };
    expect(saveReadiness(CHAIN, validateChain(CHAIN, MODELS, partial), partial, true)).toEqual({ ok: false, reason: "Some blocks could not be checked for this role." });
  });
});

describe("carryVerdicts", () => {
  it("keeps verdicts only for unchanged blocks", () => {
    const edited = updateStep(CHAIN, "t1", (s) => (s.type === "try" ? { ...s, max_attempts: 3 } : s));
    const carried = carryVerdicts(T2_INELIGIBLE, CHAIN, edited);
    expect(Object.keys(carried.steps)).toEqual(["t2"]);
    expect(carried.minimum_tier).toBe("strong");
  });
});

describe("editing", () => {
  it("moves blocks but never past the end block", () => {
    expect(ids(moveStep(CHAIN, 0, 2))).toEqual(["w1", "t2", "t1", "e1"]);
    expect(ids(moveStep(CHAIN, 0, 3))).toEqual(["w1", "t2", "t1", "e1"]);
    expect(ids(moveStep(CHAIN, 2, -4))).toEqual(["t2", "t1", "w1", "e1"]);
    expect(moveStep(CHAIN, 3, 0)).toBe(CHAIN);
    expect(moveStep(CHAIN, 2, 2)).toBe(CHAIN);
    expect(moveStep(CHAIN, 9, 0)).toBe(CHAIN);
  });

  it("inserts above the end block, and an end block replaces the old one", () => {
    const w = { id: "w9", type: "wait" as const, seconds: 5 };
    expect(insertStep(CHAIN, 99, w)).toEqual({ steps: [...CHAIN.slice(0, 3), w, CHAIN[3]], index: 3 });
    expect(insertStep(CHAIN, 1, w).index).toBe(1);
    const stop = { id: "s9", type: "stop" as const };
    expect(insertStep(CHAIN, 0, stop)).toEqual({ steps: [...CHAIN.slice(0, 3), stop], index: 3 });
    expect(insertStep([], 0, tryStep("x")).index).toBe(0);
  });

  it("removes and updates blocks", () => {
    expect(ids(removeStep(CHAIN, 1))).toEqual(["t1", "t2", "e1"]);
    expect(removeStep(CHAIN, 7)).toBe(CHAIN);
    expect(updateStep(CHAIN, "w1", (s) => s)).toBe(CHAIN);
    const u = updateStep(CHAIN, "w1", (s) => (s.type === "wait" ? { ...s, seconds: 60 } : s));
    expect(u[1]).toEqual({ id: "w1", type: "wait", seconds: 60 });
    expect(u[0]).toBe(CHAIN[0]);
  });

  it("adds and removes conditions in canonical order", () => {
    const t = tryStep("t", { on_failure: ["network"] });
    expect(addCondition(t, "rate_limited").on_failure).toEqual(["rate_limited", "network"]);
    expect(addCondition(t, "network")).toBe(t);
    expect(removeCondition(t, "network").on_failure).toEqual([]);
    expect(removeCondition(t, "any")).toBe(t);
  });

  it("places new palette blocks below the focused block, above the end", () => {
    expect(insertionIndex(CHAIN, null)).toBe(3);
    expect(insertionIndex(CHAIN, 0)).toBe(1);
    expect(insertionIndex(CHAIN, 3)).toBe(3);
    expect(insertionIndex([], null)).toBe(0);
  });
});

describe("dropTarget", () => {
  const mids = [10, 30, 50, 70];
  it("computes the landing index while dragging down and up", () => {
    expect(dropTarget(mids, 5, 0)).toBe(0);
    expect(dropTarget(mids, 35, 0)).toBe(1);
    expect(dropTarget(mids, 55, 0)).toBe(2);
    expect(dropTarget(mids, 25, 2)).toBe(1);
    expect(dropTarget(mids, 0, 2)).toBe(0);
    expect(dropTarget(mids, 45, 2)).toBe(2);
  });
});

describe("diffChains", () => {
  it("reports identical chains as unchanged", () => {
    const d = diffChains(CHAIN, { steps: CHAIN, reasons: {}, summary: null });
    expect(d.map((e) => e.kind)).toEqual(["same", "same", "same", "same"]);
    expect(diffHasChanges(d)).toBe(false);
  });

  it("finds added, removed and changed blocks with reasons", () => {
    const proposed: ChainStep[] = [
      tryStep("p1", { max_attempts: 3 }),
      tryStep("p2", { target: { kind: "local", account_id: "acc-l1", model_id: "tiny-3" } }),
      { id: "p3", type: "stop" },
    ];
    const d = diffChains(CHAIN, { steps: proposed, reasons: { p1: "Best model first.", p2: "Free when the cloud is down." }, summary: null });
    expect(d.map((e) => `${e.kind}:${(e.after ?? e.before)!.id}`)).toEqual(["changed:p1", "removed:w1", "removed:t2", "removed:e1", "added:p2", "added:p3"]);
    const changed = d.find((e) => e.kind === "changed")!;
    expect(changed.changes).toEqual(["Attempts 2 to 3"]);
    expect(changed.reason).toBe("Best model first.");
    expect(d.find((e) => e.after?.id === "p2")?.reason).toBe("Free when the cloud is down.");
    expect(diffHasChanges(d)).toBe(true);
  });

  it("recognises moved blocks instead of remove plus add", () => {
    const proposed = [CHAIN[2]!, CHAIN[1]!, CHAIN[0]!, CHAIN[3]!].map((s) => ({ ...s, id: `p-${s.id}` }));
    const d = diffChains(CHAIN, { steps: proposed, reasons: {}, summary: null });
    expect(d.filter((e) => e.kind === "removed")).toEqual([]);
    expect(d.filter((e) => e.kind === "moved").length).toBeGreaterThan(0);
    expect(d.length).toBe(4);
  });

  it("describes condition and wait changes", () => {
    const proposed: ChainStep[] = [tryStep("t1", { on_failure: ["rate_limited", "network"] }), { id: "w1", type: "wait", seconds: 60 }, CHAIN[2]!, CHAIN[3]!];
    const d = diffChains(CHAIN, { steps: proposed, reasons: {}, summary: null });
    expect(d[0]!.changes).toEqual(["Moves on when: Rate limited, Network problem (was Any problem)"]);
    expect(d[1]!.changes).toEqual(["Wait 30 s to 1 min"]);
  });

  it("keys blocks by type, model and account", () => {
    expect(identityKey(CHAIN[0]!)).toBe("try:provider:anthropic:big-1");
    expect(identityKey(CHAIN[2]!)).toBe("try:account:acc-a1:small-1");
    expect(identityKey(CHAIN[1]!)).toBe("wait");
  });
});

describe("history", () => {
  it("undoes and redoes", () => {
    let h = createHistory(1);
    h = pushHistory(h, 2);
    h = pushHistory(h, 3);
    expect(canUndo(h)).toBe(true);
    h = undo(h);
    expect(h.present).toBe(2);
    expect(canRedo(h)).toBe(true);
    h = redo(h);
    expect(h.present).toBe(3);
    expect(redo(h)).toBe(h);
    expect(undo(createHistory(0)).present).toBe(0);
  });

  it("drops the redo branch on a new edit", () => {
    let h = pushHistory(pushHistory(createHistory("a"), "b"), "c");
    h = pushHistory(undo(h), "d");
    expect(h.future).toEqual([]);
    expect(undo(h).present).toBe("b");
  });

  it("coalesces edits with the same key and ignores no-ops", () => {
    let h = createHistory(0);
    h = pushHistory(h, 1, "attempts:t1");
    h = pushHistory(h, 2, "attempts:t1");
    h = pushHistory(h, 3, "attempts:t1");
    expect(h.past).toEqual([0]);
    expect(undo(h).present).toBe(0);
    expect(pushHistory(h, 3)).toBe(h);
    // After an undo the next keyed edit starts a new step.
    const after = pushHistory(undo(h), 5, "attempts:t1");
    expect(after.past).toEqual([0]);
  });

  it("keeps a bounded past", () => {
    let h = createHistory(0);
    for (let i = 1; i <= 10; i += 1) h = pushHistory(h, i, null, 3);
    expect(h.past).toEqual([7, 8, 9]);
  });
});

describe("palette", () => {
  it("groups by provider, local providers last, best tier first", () => {
    const g = groupPalette(MODELS, "");
    expect(g.map((x) => x.provider_name)).toEqual(["Anthropic", "OpenAI", "Ollama"]);
    expect(g[0]!.models.map((m) => `${m.display_name}:${m.tier}:${m.accounts.length}`)).toEqual(["Big One:frontier:2", "Small One:light:1"]);
    expect(g[2]!.local).toBe(true);
  });

  it("searches names, ids, providers, accounts and tiers", () => {
    expect(groupPalette(MODELS, "small").flatMap((g) => g.models.map((m) => m.model_id))).toEqual(["small-1"]);
    expect(groupPalette(MODELS, "this pc").flatMap((g) => g.models.map((m) => m.model_id))).toEqual(["tiny-3"]);
    expect(groupPalette(MODELS, "openai mid").length).toBe(1);
    expect(groupPalette(MODELS, "light").flatMap((g) => g.models.map((m) => m.model_id))).toEqual(["small-1"]);
    expect(groupPalette(MODELS, "nothing-like-this")).toEqual([]);
  });

  it("judges minimum tiers but never judges unrated models", () => {
    expect(belowMinimum("light", "strong")).toBe(true);
    expect(belowMinimum("frontier", "strong")).toBe(false);
    expect(belowMinimum("unrated", "strong")).toBe(false);
    expect(belowMinimum("light", null)).toBe(false);
  });
});

describe("chainKey", () => {
  it("changes with content", () => {
    expect(chainKey(CHAIN)).toBe(chainKey(CHAIN.map((s) => ({ ...s }))));
    expect(chainKey(CHAIN)).not.toBe(chainKey(moveStep(CHAIN, 0, 1)));
  });
});

describe("chainChange", () => {
  it("reports the chain only when its content changed", () => {
    const key = chainKey(CHAIN);
    expect(chainChange(key, CHAIN.map((s) => ({ ...s })), "emp-1")).toBeNull();
    const moved = moveStep(CHAIN, 0, 1);
    const change = chainChange(key, moved, "emp-1");
    expect(change).toEqual({ key: chainKey(moved), chain: { version: 1, employee_id: "emp-1", steps: moved } });
    expect(change?.chain.steps).not.toBe(moved);
  });
});
