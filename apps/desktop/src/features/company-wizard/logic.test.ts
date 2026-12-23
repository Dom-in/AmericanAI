import { describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { GEMINI, LIMITED, LOCAL_SMALL, OPUS, POOL, REPORT, SIGNED_OUT, TEMPLATES } from "./fixtures.test-data";
import {
  DRAFT_BOSS_ID,
  PROBE_END_ID,
  STATUS_INFO,
  applyTemplate,
  bossCandidates,
  bossMinimumText,
  bossPlaceInChain,
  buildCreateRequest,
  chainWarnings,
  chooseBoss,
  connectionKindsIn,
  emptyDraft,
  stepAnnouncement,
  furthestReachable,
  initialBossChain,
  poolProbeChain,
  stepProblem,
  summarise,
  toModelOptions,
  validateBasics,
  type WizardContext,
  type WizardDraft,
} from "./logic";

const ids = () => {
  let n = 0;
  return () => `id-${++n}`;
};

const ctx: WizardContext = { templates: TEMPLATES, candidates: bossCandidates(POOL, REPORT) };

describe("accessibility text", () => {
  it("announces the step's position and title", () => {
    expect(stepAnnouncement(0)).toBe("Step 1 of 5: Basics");
    expect(stepAnnouncement(4)).toBe("Step 5 of 5: Review and create");
    expect(stepAnnouncement(9)).toBe("");
  });

  it("lists each connection kind present once, in a fixed order", () => {
    expect(connectionKindsIn(["local", "api_key", "local"])).toEqual(["api_key", "local"]);
    expect(connectionKindsIn(POOL.map((p) => p.connection))).toEqual(["api_key", "subscription", "local"]);
    expect(connectionKindsIn([])).toEqual([]);
  });
});

function readyDraft(): WizardDraft {
  const d = emptyDraft();
  return chooseBoss({ ...d, basics: { name: "Acme", mission: "Make things", template_id: null } }, OPUS, ids());
}

describe("basics", () => {
  it("needs a name and a known template", () => {
    expect(validateBasics({ name: "  ", mission: "", template_id: null }, TEMPLATES).name).toMatch(/name/);
    expect(validateBasics({ name: "A", mission: "", template_id: "gone" }, TEMPLATES).template).toMatch(/no longer available/);
    expect(validateBasics({ name: "A", mission: "x".repeat(1001), template_id: null }, TEMPLATES).mission).toMatch(/1001/);
    expect(validateBasics({ name: "A", mission: "", template_id: "solo_founder" }, TEMPLATES)).toEqual({ name: null, mission: null, template: null });
  });

  it("fills name and mission from a template without overwriting what was typed", () => {
    const empty = { name: "", mission: "", template_id: null };
    const studio = applyTemplate(empty, TEMPLATES, "software_studio");
    expect(studio).toEqual({ name: "Software Studio", mission: "Ship good software.", template_id: "software_studio" });
    // Still the template's text, so it follows the next template.
    expect(applyTemplate(studio, TEMPLATES, "solo_founder")).toEqual({ name: "Solo Founder", mission: "", template_id: "solo_founder" });
    // Typed text stays.
    const typed = applyTemplate({ ...studio, name: "Acme" }, TEMPLATES, null);
    expect(typed).toEqual({ name: "Acme", mission: "", template_id: null });
  });
});

describe("boss candidates", () => {
  it("probes every pool item in one chain keyed by item id", () => {
    const chain = poolProbeChain(POOL);
    expect(chain.steps.map((s) => s.id)).toEqual([...POOL.map((p) => p.id), PROBE_END_ID]);
    expect(chain.steps[0]).toMatchObject({ type: "try", target: { kind: "local", account_id: "acc-ollama", model_id: "small" } });
    expect(chain.steps[1]).toMatchObject({ target: { kind: "account", account_id: "acc-gem" } });
  });

  it("greys out weak and unusable agents with the reason, selectable ones first", () => {
    const list = bossCandidates(POOL, REPORT);
    expect(list.map((c) => [c.item.id, c.selectable])).toEqual([
      [OPUS.id, true],
      [GEMINI.id, true],
      [SIGNED_OUT.id, false],
      [LOCAL_SMALL.id, false],
    ]);
    expect(list.find((c) => c.item.id === LOCAL_SMALL.id)?.reason).toBe("A CEO needs a Frontier model; Small Local is Light.");
    expect(list.find((c) => c.item.id === SIGNED_OUT.id)?.reason).toMatch(/Sign in again/);
  });

  it("lets the owner choose a boss only advice is against, with the warning, after those that fit", () => {
    const report = { ...REPORT, steps: { ...REPORT.steps, [LOCAL_SMALL.id]: { owner_choice: false, eligible: false, reason: "A CEO needs a Frontier model; Small Local is Light.", advice: true } } };
    const list = bossCandidates(POOL, report);
    expect(list.map((c) => [c.item.id, c.selectable])).toEqual([
      [OPUS.id, true],
      [GEMINI.id, true],
      [LOCAL_SMALL.id, true],
      [SIGNED_OUT.id, false],
    ]);
    const small = list.find((c) => c.item.id === LOCAL_SMALL.id);
    expect(small).toMatchObject({ reason: null, warning: "A CEO needs a Frontier model; Small Local is Light." });
    // A signed-out connection stays off whatever the report says: that is not advice.
    expect(list.find((c) => c.item.id === SIGNED_OUT.id)?.warning).toBeNull();

    const warnedCtx: WizardContext = { templates: TEMPLATES, candidates: list };
    const d = chooseBoss(readyDraft(), LOCAL_SMALL);
    expect(stepProblem("boss", d, warnedCtx)).toBeNull();
    expect(chainWarnings(d, warnedCtx)).toEqual([{ name: LOCAL_SMALL.display_name, warning: small?.warning }]);
    // Warnings need the owner's answer first; with it, the acceptance is passed on.
    expect(buildCreateRequest(d, warnedCtx)).toBeNull();
    expect(buildCreateRequest(d, warnedCtx, true)?.accept_warnings).toBe(true);
    expect(summarise(d, warnedCtx).at(-1)).toMatchObject({ label: "Warnings", value: LOCAL_SMALL.display_name });
    // Nothing to warn about: nothing is confirmed.
    expect(buildCreateRequest(readyDraft(), ctx)?.accept_warnings).toBe(false);
    expect(buildCreateRequest(readyDraft(), ctx, true)?.accept_warnings).toBe(false);
  });

  it("treats only ready items as usable; a reached limit is not", () => {
    expect(Object.entries(STATUS_INFO).filter(([, info]) => info.usable).map(([status]) => status)).toEqual(["ready"]);
    expect(STATUS_INFO.limit_reached.usable).toBe(false);
  });

  it("checks the status before the backend's verdict", () => {
    // The backend rates a non-ready item as not eligible with a reason about something else; the status is what the owner needs to see.
    const report = { minimum_tier: "frontier" as const, steps: { [LIMITED.id]: { owner_choice: false, eligible: false, reason: "Some unrelated reason." }, [SIGNED_OUT.id]: { owner_choice: false, eligible: false, reason: "Some unrelated reason." } } };
    const [limited, signedOut] = bossCandidates([LIMITED, SIGNED_OUT], report).sort((a, b) => a.item.id.localeCompare(b.item.id));
    expect(limited).toMatchObject({ selectable: false, reason: expect.stringMatching(/limit or credit is used up/) });
    expect(signedOut).toMatchObject({ selectable: false, reason: expect.stringMatching(/Sign in again/) });
    // A status message from the backend wins over the generic text, and no verdict is needed to reject it.
    const [withMessage] = bossCandidates([{ ...LIMITED, status_message: "Resets at 14:00." }], { minimum_tier: null, steps: {} });
    expect(withMessage?.reason).toBe("Resets at 14:00.");
  });

  it("treats an item the backend did not rate as not selectable", () => {
    const [only] = bossCandidates([OPUS], { minimum_tier: "frontier", steps: {} });
    expect(only?.selectable).toBe(false);
  });

  it("uses the minimum tier when the backend gives no reason", () => {
    const [only] = bossCandidates([LOCAL_SMALL], { minimum_tier: "strong", steps: { [LOCAL_SMALL.id]: { owner_choice: false, eligible: false, reason: null } } });
    expect(only?.reason).toBe("A boss needs a Strong model or better.");
    expect(bossMinimumText({ minimum_tier: "frontier", steps: {} })).toBe("A boss needs a Frontier model.");
    expect(bossMinimumText({ minimum_tier: null, steps: {} })).toBeNull();
  });

  it("maps pool items to editor model options", () => {
    const [local, , , signedOut] = toModelOptions(POOL);
    expect(local).toMatchObject({ local: true, available: true, tier: "light" });
    expect(signedOut?.available).toBe(false);
  });
});

describe("boss chain", () => {
  it("starts with the boss on its own connection, then asks the owner", () => {
    expect(initialBossChain(OPUS, ids())).toEqual([
      { id: "id-1", type: "try", target: { kind: "account", account_id: "acc-claude", model_id: "opus" }, max_attempts: 2, on_failure: ["any"] },
      { id: "id-2", type: "ask_owner" },
    ]);
  });

  it("resets the chain only when the boss changes", () => {
    const d = readyDraft();
    expect(chooseBoss(d, OPUS)).toBe(d);
    const other = chooseBoss(d, GEMINI, ids());
    expect(other.boss_item_id).toBe(GEMINI.id);
    expect(other.boss_chain?.[0]).toMatchObject({ target: { account_id: "acc-gem" } });
  });

  it("knows where the boss sits in its chain", () => {
    const chain = initialBossChain(OPUS, ids());
    expect(bossPlaceInChain(chain, OPUS)).toBe("first");
    expect(bossPlaceInChain([...initialBossChain(GEMINI, ids()).slice(0, 1), ...chain], OPUS)).toBe("later");
    expect(bossPlaceInChain(initialBossChain(GEMINI, ids()), OPUS)).toBe("missing");
    const providerWide = [{ id: "p", type: "try" as const, target: { kind: "provider" as const, provider: "anthropic", model_id: "opus" }, max_attempts: 1, on_failure: ["any" as const] }];
    expect(bossPlaceInChain(providerWide, OPUS)).toBe("first");
  });
});

describe("steps", () => {
  it("blocks each step until it is complete", () => {
    const d = emptyDraft();
    expect(stepProblem("basics", d, ctx)).toMatch(/name/);
    expect(stepProblem("boss", d, { ...ctx, candidates: null })).toMatch(/Waiting/);
    expect(stepProblem("boss", d, ctx)).toBe("Choose a boss.");
    expect(stepProblem("chain", d, ctx)).toBe("Choose a boss first.");
    expect(stepProblem("team", d, ctx)).toBeNull();
    expect(furthestReachable(d, ctx)).toBe(0);
  });

  it("refuses a boss that is not selectable", () => {
    const d = { ...readyDraft(), boss_item_id: LOCAL_SMALL.id };
    expect(stepProblem("boss", d, ctx)).toMatch(/cannot be the boss: A CEO needs a Frontier model/);
    expect(stepProblem("boss", { ...d, boss_item_id: "gone" }, ctx)).toMatch(/no longer connected/);
  });

  it("checks the chain's shape", () => {
    const d = readyDraft();
    expect(stepProblem("chain", d, ctx)).toBeNull();
    expect(stepProblem("chain", { ...d, boss_chain: [{ id: "e", type: "ask_owner" }] }, ctx)).toMatch(/at least one Try block/);
  });

  it("lets the owner reach review once everything is filled in", () => {
    const d = readyDraft();
    expect(furthestReachable(d, ctx)).toBe(4);
    expect(stepProblem("review", d, ctx)).toBeNull();
  });
});

describe("create request and summary", () => {
  it("builds the request with trimmed basics and the draft boss id", () => {
    const d = { ...readyDraft(), basics: { name: " Acme ", mission: " Make things ", template_id: "software_studio" }, boss_staffing_mode: "auto_within_rules" as const };
    const req = buildCreateRequest(d, ctx);
    expect(req).toMatchObject({
      basics: { name: "Acme", mission: "Make things", template_id: "software_studio" },
      boss: { pool_item_id: OPUS.id, connection: "subscription", provider: "anthropic", account_id: "acc-claude", model_id: "opus" },
      boss_chain: { version: 1, employee_id: "00000000-0000-0000-0000-000000000000" },
      boss_staffing_mode: "auto_within_rules",
    });
    expect(DRAFT_BOSS_ID).toBe("00000000-0000-0000-0000-000000000000");
    expect(req?.boss_chain.steps).toHaveLength(2);
  });

  it("sends the boss's title in the owner's language", async () => {
    await setLocale("pl");
    try {
      expect(buildCreateRequest(readyDraft(), ctx)?.boss_title).toBe("Prezes zarządu");
    } finally {
      await setLocale("en");
    }
    expect(buildCreateRequest(readyDraft(), ctx)?.boss_title).toBe("Chief Executive Officer");
  });

  it("returns null while something is missing", () => {
    expect(buildCreateRequest(emptyDraft(), ctx)).toBeNull();
  });

  it("summarises every choice", () => {
    const d = { ...readyDraft(), basics: { name: "Acme", mission: "", template_id: "software_studio" } };
    d.boss_chain = [...(d.boss_chain ?? []).slice(0, 1), ...initialBossChain(GEMINI, ids())];
    const rows = summarise(d, ctx);
    const byLabel = Object.fromEntries(rows.map((r) => [r.label, r]));
    expect(byLabel["Mission"]?.value).toBe("No mission yet");
    expect(byLabel["Start from"]?.value).toBe("Software Studio template");
    expect(byLabel["Start from"]?.detail).toMatch(/plus 8 people/);
    expect(byLabel["Boss"]?.value).toBe("Big Model, Anthropic");
    expect(byLabel["Boss"]?.detail).toBe("Signed in: Signed in as owner. Frontier tier.");
    expect(byLabel["Backup agents"]?.value).toBe("1 backup agent");
    expect(byLabel["Backup agents"]?.detail).toBe("Try Big Model (Signed in as owner), then try Pro Model (Work key), then ask me.");
    expect(byLabel["Boss chooses models and backups"]?.value).toBe("Ask me");
  });
});
