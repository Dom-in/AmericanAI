/**
 * Rendering tests. The project runs vitest in a node environment without a DOM
 * library, so these render to static markup and inspect it; interaction is
 * covered through the pure functions in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { ChainEditorBody, FallbackChainEditor } from "./FallbackChainEditor";
import { CHAIN, ELIGIBLE, MODELS, T2_CHOSEN, T2_INELIGIBLE, pendingApi } from "./fixtures.test-data";
import type { ChainStep, EligibilityReport } from "./types";

const EMPLOYEE = { id: "emp-1", name: "Ada", role_label: "CEO" };

function body(steps: ChainStep[], eligibility: EligibilityReport | null) {
  return renderToStaticMarkup(createElement(ChainEditorBody, { api: pendingApi, employee: EMPLOYEE, models: MODELS, initialSteps: steps, initialEligibility: eligibility }));
}

/** The opening tag of the button whose visible text is `label`. */
function buttonTag(html: string, label: string): string {
  const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*<\/button>/gs) ?? [];
  const found = buttons.find((b) => b.replace(/<[^>]+>/g, "") === label);
  if (!found) throw new Error(`No button "${label}"`);
  return found.slice(0, found.indexOf(">") + 1);
}

describe("FallbackChainEditor", () => {
  it("shows only a loading state until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(FallbackChainEditor, { api: pendingApi, employeeId: "emp-1" }));
    expect(html).toContain('aria-label="Loading"');
    expect(html).not.toContain("fb-block");
    expect(html).not.toContain("Save");
  });
});

describe("ChainEditorBody", () => {
  it("shows ineligible blocks in red with the reason, and cannot save", () => {
    const html = body(CHAIN, T2_INELIGIBLE);
    expect(html).toContain("fb-block-ineligible");
    expect(html).toContain("A CEO needs a Strong or Frontier model; Small One is Light.");
    expect(html).toContain("Not allowed for CEO");
    expect(html).toContain("Fix 1 problem before saving.");
    expect(buttonTag(html, "Save")).toContain("disabled");
    expect(buttonTag(html, "Apply to whole company")).toContain("disabled");
  });

  it("after a reload, shows a model kept by the owner's choice as such, with its warning still listed", () => {
    const html = body(CHAIN, T2_CHOSEN);
    expect(html).toContain("Allowed by your choice");
    expect(html.match(/Allowed for CEO/g)?.length).toBe(1);
    expect(html).toContain("May not work well: A CEO needs a Strong or Frontier model; Small One is Light.");
    expect(html).not.toContain("fb-block-ineligible");
    // Already chosen: nothing blocks applying it, and no new confirmation is pending.
    expect(buttonTag(html, "Apply to whole company")).not.toContain("disabled");
    expect(html).not.toContain("Keep models with warnings?");
  });

  it("shows tier badges and eligibility for every Try block", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(html).toMatch(/fb-tier fb-tier-frontier[^>]*>Frontier</);
    expect(html).toMatch(/fb-tier fb-tier-light[^>]*>Light</);
    expect(html.match(/Allowed for CEO/g)?.length).toBe(2);
    expect(html).not.toContain("fb-block-ineligible");
  });

  it("allows applying a valid chain; Save waits for a change", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(buttonTag(html, "Apply to whole company")).not.toContain("disabled");
    expect(buttonTag(html, "Save")).toContain("disabled");
    expect(html).toContain(">Saved<");
  });

  it("blocks saving while eligibility is unknown", () => {
    const html = body(CHAIN, null);
    expect(html).toContain("Checking which models this role may use.");
    expect(html.match(/fb-elig-pending/g)?.length).toBe(2);
  });

  it("renders conditions as chips inside the Try block's slot", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(html).toContain("Remove condition Any problem");
    expect(html).toContain("Remove condition Rate limited");
    expect(html).toContain("If it fails with");
  });

  it("starts empty when the employee has no chain, with the palette grouped by provider", () => {
    const html = body([], null);
    expect(html).toContain("No backup models yet.");
    const order = ["Anthropic", "OpenAI", "Ollama"].map((p) => html.indexOf(`>${p}`));
    expect(order.every((i) => i >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    expect(html).toContain("Add at least one Try block.");
  });

  it("marks palette models below the role's minimum", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(html).toContain("Below what a CEO may use");
    expect(html).toContain("A CEO may use Strong models or better.");
  });

  it("labels the local Try variant", () => {
    const local: ChainStep[] = [{ id: "l1", type: "try", target: { kind: "local", account_id: "acc-l1", model_id: "tiny-3" }, max_attempts: 1, on_failure: [] }, { id: "s", type: "stop" }];
    const html = body(local, { minimum_tier: null, steps: { l1: { owner_choice: false, eligible: true, reason: null } } });
    expect(html).toContain("fb-block-local");
    expect(html).toContain("Try local");
    expect(html).toMatch(/fb-tier-unrated[^>]*>Unrated</);
  });
});

describe("accessibility", () => {
  it("shows the keyboard model as a visible hint line, not only in a label", () => {
    const html = body(CHAIN, ELIGIBLE);
    const hint = html.match(/<p class="fb-keys">.*?<\/p>/s)?.[0] ?? "";
    for (const text of ["select a block", "move it", "remove it", "add a block", "undo"]) expect(hint).toContain(text);
    expect(hint).toContain('<kbd class="kbd">Alt</kbd>');
    expect(hint).toContain('<kbd class="kbd">Delete</kbd>');
    expect(body([], null)).not.toContain("fb-keys");
  });

  it("marks errors and warnings by shape and spoken prefix, not colour alone", () => {
    const html = body(CHAIN, T2_INELIGIBLE);
    expect(html).toMatch(/fb-issue fb-issue-error"><span class="status status-danger status-mark fb-issue-mark"><span class="status-dot" aria-hidden="true"><\/span><span class="sr-only">Error:<\/span>/);
    // An empty chain has a chain-level problem, with the same marking.
    expect(body([], null)).toMatch(/fb-issue-(error|warn)"><span class="status status-(danger|warn) status-mark/);
  });

  it("renders the drag grip as a hidden span, not a button named by title", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(html).toMatch(/<span class="fb-handle" aria-hidden="true">/);
    expect(html).not.toMatch(/<button[^>]*fb-handle/);
    // No information lives only in a tooltip.
    expect(html).not.toMatch(/class="fb-(condition|tier)[^"]*"[^>]*title=/);
  });

  it("explains the failure conditions in visible text", () => {
    const html = body(CHAIN, ELIGIBLE);
    expect(html).toContain("What the failure conditions mean");
    expect(html).toContain("The AI service asks us to slow down for a while.");
  });
});

describe("hideApplyToCompany", () => {
  it("hides the company-wide button and keeps Save", () => {
    const html = renderToStaticMarkup(createElement(ChainEditorBody, { api: pendingApi, employee: EMPLOYEE, models: MODELS, initialSteps: CHAIN, initialEligibility: ELIGIBLE, hideApplyToCompany: true }));
    expect(html).not.toContain("Apply to whole company");
    expect(buttonTag(html, "Save")).toBeTruthy();
  });

  it("shows the button by default", () => {
    expect(body(CHAIN, ELIGIBLE)).toContain("Apply to whole company");
  });

  it("does not report the initial chain as a change", () => {
    const seen: unknown[] = [];
    renderToStaticMarkup(createElement(ChainEditorBody, { api: pendingApi, employee: EMPLOYEE, models: MODELS, initialSteps: CHAIN, initialEligibility: ELIGIBLE, onChange: (c) => seen.push(c) }));
    expect(seen).toEqual([]);
  });
});

describe("ChainEditorBody in Polish", () => {
  afterEach(() => setLocale("en"));

  it("translates the editor, blocks and palette with no missing keys", async () => {
    const en = body(CHAIN, ELIGIBLE);
    await setLocale("pl");
    const pl = body(CHAIN, ELIGIBLE);
    expect(pl).not.toEqual(en);
    expect(pl).toContain("Konfiguruj automatycznie");
    expect(pl).not.toMatch(/fallbackBlocks\.\w/);
    expect(body([], null)).not.toMatch(/fallbackBlocks\.\w/);
  });
});
