/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { CompanyWizard, WizardBody, loadPool, type Load, type PoolData, type WizardBodyProps } from "./CompanyWizard";
import { OPUS, POOL, REPORT, TEMPLATES, pendingApi } from "./fixtures.test-data";
import { chooseBoss, emptyDraft, type WizardDraft } from "./logic";
import type { CompanyWizardApi, WizardTemplate } from "./types";

const noop = () => {};
const readyTemplates: Load<WizardTemplate[]> = { status: "ready", data: TEMPLATES };
const readyPool: Load<PoolData> = { status: "ready", data: { pool: { items: POOL, checked_at: "2026-12-18T10:00:00Z" }, report: REPORT } };

function render(props: Partial<WizardBodyProps>): string {
  return renderToStaticMarkup(
    createElement(WizardBody, { api: pendingApi, templates: readyTemplates, pool: readyPool, onRetryTemplates: noop, onRetryPool: noop, onOpenAgents: noop, ...props }),
  );
}

function filledDraft(): WizardDraft {
  return chooseBoss({ ...emptyDraft(), basics: { name: "Acme", mission: "", template_id: null } }, OPUS);
}

/** The opening tag of the button whose visible text is `label`. */
function buttonTag(html: string, label: string): string {
  const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*<\/button>/gs) ?? [];
  const found = buttons.find((b) => b.replace(/<[^>]+>/g, "") === label);
  if (!found) throw new Error(`No button "${label}"`);
  return found.slice(0, found.indexOf(">") + 1);
}

describe("CompanyWizard", () => {
  it("shows only loading states until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(CompanyWizard, { api: pendingApi, onOpenAgents: noop }));
    expect(html).toContain('aria-label="Loading"');
    expect(html).not.toContain("Company name");
    expect(html).not.toContain("Blank company");
  });

  it("loads the pool and rates it for the CEO seat in one call", async () => {
    let asked: unknown = null;
    const api: CompanyWizardApi = {
      ...pendingApi,
      listConnectedPool: async () => ({ items: POOL, checked_at: "x" }),
      checkEligibility: async (position, chain) => {
        asked = { position, ids: chain.steps.map((s) => s.id) };
        return REPORT;
      },
    };
    const data = await loadPool(api);
    expect(data.report).toBe(REPORT);
    expect(asked).toMatchObject({ position: "ceo", ids: expect.arrayContaining(POOL.map((p) => p.id)) });
  });

  it("lets the owner rate a model that cannot be the boss yet, but not practice mode", () => {
    const unrated = { ...OPUS, tier: "unrated" as const };
    const practice = { ...OPUS, id: "practice", provider: "mock", display_name: "Practice", tier: "unrated" as const };
    const report = { minimum_tier: "frontier" as const, steps: { [unrated.id]: { owner_choice: false, eligible: false, reason: "not rated" }, practice: { owner_choice: false, eligible: false, reason: "not rated" } } };
    const html = render({ initialStep: 1, initialDraft: filledDraft(), pool: { status: "ready", data: { pool: { items: [unrated, practice], checked_at: "x" }, report } } });
    expect(html).toContain(`aria-label="Your rating of ${OPUS.display_name}"`);
    expect(html).toContain('<option value="frontier">Frontier</option>');
    expect(html).not.toContain("Your rating of Practice");
    expect(html).toContain("give one your own rating below");
  });

  it("does not ask for eligibility when nothing is connected", async () => {
    const api: CompanyWizardApi = { ...pendingApi, listConnectedPool: async () => ({ items: [], checked_at: "x" }), checkEligibility: () => Promise.reject(new Error("should not be called")) };
    expect((await loadPool(api)).report.steps).toEqual({});
  });
});

describe("WizardBody", () => {
  it("step 1: name, mission and template choice, with the step list", () => {
    const html = render({});
    expect(html).toContain("Step 1 of 5");
    expect(html).toContain('aria-current="step"');
    expect(html).toContain("Company name");
    expect(html).toContain("Blank company");
    expect(html).toContain("Software Studio");
    expect(html).toContain("9 people: Engineering, Design");
    // Later steps cannot be opened yet.
    expect(buttonTag(html, "2Choose the boss (not available yet)")).toContain("disabled");
  });

  it("step 1: an error loading templates offers a retry", () => {
    const html = render({ templates: { status: "error", error: new Error("boom") } });
    expect(html).toContain("Could not load the company templates");
    expect(html).toContain("Try again");
    expect(html).not.toContain("Company name");
  });

  it("step 2: cards show connection kind, tier and status; weak ones are greyed out with the reason", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 1 });
    expect(html).toContain("Signed in");
    expect(html).toContain("API key");
    expect(html).toContain("Local");
    expect(html).toMatch(/fb-tier fb-tier-frontier[^>]*>Frontier</);
    expect(html).toMatch(/fb-tier fb-tier-light[^>]*>Light</);
    expect(html).toContain("Needs sign-in");
    expect(html).toContain("A CEO needs a Frontier model; Small Local is Light.");
    expect(html.match(/cw-option is-disabled/g)?.length).toBe(2);
    expect(html).toMatch(/<input type="radio"[^>]*name="cw-boss"[^>]*checked=""/);
    expect(html).toContain("A boss needs a Frontier model.");
  });

  it("step 2: a card's details and the reason it is greyed out are tied to its radio; connection kinds are explained in text", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 1 });
    const radios = html.match(/<input type="radio"[^>]*name="cw-boss"[^>]*>/g) ?? [];
    expect(radios.length).toBeGreaterThan(0);
    for (const r of radios) expect(r).toMatch(/aria-labelledby="[^"]+-title" aria-describedby="[^"]+-meta [^"]+-badges/);
    const disabled = radios.find((r) => r.includes("disabled") && r.includes("-reason")) ?? "";
    const reasonId = disabled.match(/(\S+-reason)"/)?.[1];
    expect(reasonId).toBeTruthy();
    expect(html).toMatch(new RegExp(`id="${reasonId}"><span class="cw-option-reason-label">Not available: </span>`));
    expect(html).toContain("<dt>API key</dt><dd>Uses an API key; the AI service charges for each use.</dd>");
    expect(html).not.toMatch(/class="cw-kind"[^>]*title=/);
  });

  it("step 1: a template warning is tied to its group", () => {
    const html = render({ initialDraft: { ...emptyDraft(), basics: { name: "Acme", mission: "", template_id: "gone" } } });
    expect(html).toContain('<fieldset class="cw-fieldset" aria-describedby="cw-template-warn">');
    expect(html).toContain('id="cw-template-warn"');
  });

  it("step 2: nothing connected shows a way to AI accounts", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 1, pool: { status: "ready", data: { pool: { items: [], checked_at: "x" }, report: { minimum_tier: null, steps: {} } } } });
    expect(html).toContain("No agents connected yet");
    expect(html).toContain("Open AI accounts");
    expect(buttonTag(html, "Next")).toContain("disabled");
  });

  it("step 2: loading and errors while the pool is read", () => {
    expect(render({ initialStep: 1, initialDraft: filledDraft(), pool: { status: "loading" } })).toContain('aria-label="Loading"');
    expect(render({ initialStep: 1, initialDraft: filledDraft(), pool: { status: "error", error: new Error("x") } })).toContain("Could not read your connected agents");
  });

  it("step 3: embeds the fallback chain editor for the boss", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 2 });
    expect(html).toContain("Who steps in for the boss");
    expect(html).toContain("Every change is kept for this company as you make it");
    // The shared editor loads through the boss adapter; its first frame is a loading state.
    expect(html).toContain('aria-label="Loading"');
  });

  it("step 4: three choices with explanations and the rules", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 3 });
    expect(html).toContain("Boss chooses models and backups");
    expect(html).toContain("Ask me");
    expect(html).toContain("Automatically, within the rules");
    expect(html).toContain("I&#x27;ll do it myself");
    expect(html).toContain("The boss can only use agents you connected in AI accounts.");
    expect(html).toContain("can never give a manager position a weak model");
    expect(html).toMatch(/<input type="radio"[^>]*name="cw-mode"[^>]*checked=""[^>]*>/);
  });

  it("step 5: summary and an enabled Create button", () => {
    const html = render({ initialDraft: filledDraft(), initialStep: 4 });
    expect(html).toContain("Big Model, Anthropic");
    expect(html).toContain("No backup agents");
    expect(html).toContain("Blank company");
    expect(buttonTag(html, "Create company")).not.toContain("disabled");
    expect(html).toContain('aria-label="Change boss"');
  });
});

describe("WizardBody in Polish", () => {
  afterEach(() => setLocale("en"));

  it("translates every step with no missing keys", async () => {
    for (const initialStep of [0, 1, 3, 4]) {
      const props = { initialStep, initialDraft: filledDraft(), templates: readyTemplates, pool: readyPool };
      const en = render(props);
      await setLocale("pl");
      const pl = render(props);
      await setLocale("en");
      expect(pl).not.toEqual(en);
      expect(pl).not.toMatch(/companyWizard\.\w/);
    }
    await setLocale("pl");
    expect(render({ initialStep: 4, initialDraft: filledDraft(), templates: readyTemplates, pool: readyPool })).toContain("Utwórz firmę");
  });
});
