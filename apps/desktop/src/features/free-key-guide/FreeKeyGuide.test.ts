/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { FREE_KEY_PROVIDERS } from "./data";
import { FreeKeyGuide, type FreeKeyGuideProps } from "./FreeKeyGuide";
import type { GuideState } from "./types";

const adapter = { openExternal: () => {}, onKeyReady: () => {} };
const render = (extra: Partial<FreeKeyGuideProps> = {}) => renderToStaticMarkup(createElement(FreeKeyGuide, { adapter, ...extra }));
const at = (step: GuideState["step"], provider = "gemini", acknowledged = step !== "create"): GuideState => ({ step, provider, opened: false, acknowledged });
const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"');

describe("FreeKeyGuide", () => {
  it("lists every sourced vendor with its free tier on the first step", () => {
    const html = render();
    const text = textOf(html);
    expect(text).toContain("Step 1 of 3: Choose an AI service");
    for (const p of FREE_KEY_PROVIDERS) {
      expect(text).toContain(p.name);
      expect(html).toContain(`value="${p.kind}"`);
    }
    expect(html).toMatch(/<button[^>]*aria-disabled="true"[^>]*>.*Next/);
  });

  it("preselects initialProvider and enables Next", () => {
    const html = render({ initialProvider: "open_router" });
    expect(html).toMatch(/checked="" value="open_router"/);
    expect(html).not.toMatch(/<button[^>]*disabled="(true)?"[^>]*><span>Next/);
  });

  it("ignores an unknown initialProvider", () => {
    expect(render({ initialProvider: "nope" })).not.toContain('checked=""');
  });

  it("shows the key page, limits labelled as changing, data use and source", () => {
    const p = FREE_KEY_PROVIDERS[0]!;
    const text = textOf(render({ initialState: at("create", p.kind) }));
    expect(text).toContain("Step 2 of 3");
    expect(text).toContain(`Open ${p.name}`);
    expect(text).toContain(p.create_key_url);
    expect(text).toContain("May change");
    expect(text).toContain(p.data_use);
    expect(text).toContain(p.source_url);
    expect(text).toContain(`Checked ${p.checked}`);
    expect(text).toContain("I have read the limits and how my data is used");
    expect(text).toContain("never sees your password");
  });

  it("keeps Next off until the limits are acknowledged", () => {
    expect(render({ initialState: at("create", "gemini", false) })).toMatch(/aria-disabled="true"[^>]*><span>Next/);
    expect(render({ initialState: at("create", "gemini", true) })).not.toMatch(/disabled="(true)?"[^>]*><span>Next/);
  });

  it("uses an empty uncontrolled password field for the key", () => {
    const html = render({ initialState: at("paste") });
    const input = html.match(/<input[^>]*type="password"[^>]*>/)?.[0] ?? "";
    expect(input).not.toBe("");
    expect(input).not.toContain("value=");
    expect(input).toContain('autoComplete="off"');
    expect(html).toMatch(/aria-disabled="true"[^>]*>.*Add key/);
    expect(textOf(html)).toContain("You will not see it again");
  });

  it("confirms on the last step and offers Close only with onClose", () => {
    expect(textOf(render({ initialState: at("done") }))).toContain("is connected with your free key");
    expect(render({ initialState: at("done") })).not.toContain(">Close<");
    expect(render({ initialState: at("done"), onClose: () => {} })).toContain(">Close<");
  });

  it("says so when no vendor is listed", () => {
    expect(textOf(render({ providers: [] }))).toContain("No AI service with a free key is listed yet.");
  });
});

describe("FreeKeyGuide in Polish", () => {
  afterEach(() => setLocale("en"));

  it("translates every step, the vendor facts included, with no missing keys", async () => {
    for (const step of ["choose", "create", "paste", "done"] as const) {
      const en = textOf(render({ initialState: at(step), onClose: () => {} }));
      await setLocale("pl");
      const pl = textOf(render({ initialState: at(step), onClose: () => {} }));
      await setLocale("en");
      expect(pl).not.toEqual(en);
      expect(pl).not.toMatch(/freeKeyGuide\.\w/);
    }
    await setLocale("pl");
    const create = textOf(render({ initialState: at("create") }));
    expect(create).toContain("Krok 2 z 3");
    expect(create).not.toContain(FREE_KEY_PROVIDERS[0]!.data_use);
  });
});
