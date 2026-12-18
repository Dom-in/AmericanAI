/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FirstRun, type FirstRunProps } from "./FirstRun";
import { EMPTY_CONNECTIONS, initialState } from "./logic";
import { S, SIGN_IN_VENDORS } from "./strings";
import type { Connections, FirstRunAdapter, FirstRunState } from "./types";

const noop = () => {};
const adapter: FirstRunAdapter = {
  onLocale: noop,
  getConnections: async () => EMPTY_CONNECTIONS,
  addApiKey: noop,
  saveApiKey: noop,
  openExternal: noop,
  startCompanyWizard: noop,
  saveExtras: noop,
  finish: noop,
};
const render = (extra: Partial<FirstRunProps> = {}) => renderToStaticMarkup(createElement(FirstRun, { adapter, ...extra }));
const at = (step: FirstRunState["step"], more: Partial<FirstRunState> = {}): FirstRunState => ({ ...initialState(), step, ...more });
const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"');
const nextDisabled = (html: string) => /<button[^>]*disabled=""[^>]*>(?:(?!<\/button>).)*Next/.test(html);

describe("FirstRun", () => {
  it("lists languages by native name as a radio group with one Tab stop", () => {
    const html = render({ adapter: { ...adapter, currentLocale: "pl" } });
    const text = textOf(html);
    expect(text).toContain("Step 1 of 5: Language");
    for (const name of ["English", "Polski", "Svenska", "Deutsch", "Español", "Français", "Українська", "Português (Brasil)"]) expect(text).toContain(name);
    expect(html).toContain('role="radiogroup"');
    expect(html).toMatch(/aria-checked="true" lang="pl"/);
    expect(html.match(/tabindex="0"/g)).toHaveLength(1);
    expect(nextDisabled(html)).toBe(false);
  });

  it("uses the adapter's locales when given", () => {
    const text = textOf(render({ adapter: { ...adapter, locales: [{ code: "sv", nativeName: "Svenska" }] } }));
    expect(text).toContain("Svenska");
    expect(text).not.toContain("Polski");
  });

  it("shows the three ways to connect and blocks Next until one is connected or skipped", () => {
    const html = render({ initialState: at("connect") });
    const text = textOf(html);
    for (const t of [S.apiKeyTitle, S.signInTitle, S.localTitle, S.freeKeyLink, S.needsApp, "Ollama", "LM Studio", S.skipAi, S.skipAiNote, S.needOne]) expect(text).toContain(t);
    for (const v of SIGN_IN_VENDORS) expect(text).toContain(v.name);
    expect(text).not.toMatch(/Gemini CLI|Freebuff|Muse/);
    expect(nextDisabled(html)).toBe(true);
    expect(nextDisabled(render({ initialState: at("connect", { skipAi: true }) }))).toBe(false);
  });

  it("shows install and sign-in state from the adapter", () => {
    const c: Connections = {
      apiKeys: 1,
      signIn: [
        { vendor: "claude_code", install: "installed", signedIn: true },
        { vendor: "antigravity", install: "missing", signedIn: null },
      ],
      local: [{ runtime: "ollama", running: true, models: 2 }],
    };
    const html = render({ initialState: at("connect"), initialConnections: c });
    const text = textOf(html);
    expect(text).toContain("3 options connected");
    expect(text).toContain(S.installState.installed);
    expect(text).toContain(S.installState.missing);
    expect(text).toContain(S.getApp("Antigravity"));
    expect(text).not.toContain(S.getApp("Claude Code"));
    expect(text).toContain("Running, 2 models");
    expect(text).not.toContain(S.skipAi);
    expect(nextDisabled(html)).toBe(false);
  });

  it("offers the vendor's own sign-in only when the adapter supports it", () => {
    const c: Connections = { ...EMPTY_CONNECTIONS, signIn: [{ vendor: "antigravity", install: "installed", signedIn: false }] };
    expect(textOf(render({ initialState: at("connect"), initialConnections: c }))).not.toContain(S.openSignIn("Antigravity"));
    expect(textOf(render({ adapter: { ...adapter, openVendorSignIn: noop }, initialState: at("connect"), initialConnections: c }))).toContain(S.openSignIn("Antigravity"));
  });

  it("asks for the company wizard or a skip", () => {
    const html = render({ initialState: at("company") });
    expect(textOf(html)).toContain(S.companyWizard);
    expect(textOf(html)).toContain(S.companySkip);
    expect(nextDisabled(html)).toBe(true);
    expect(textOf(render({ initialState: at("company", { company: "skipped" }) }))).toContain(S.companySkipNote);
  });

  it("shows the extras with Discord and update checks on, Telegram for later", () => {
    const html = render({ initialState: at("extras") });
    const text = textOf(html);
    expect(html.match(/role="switch" aria-checked="true"/g)).toHaveLength(2);
    expect(html).toMatch(/<label class="field-label" for="[^"]+">Show AmericanAI on my Discord profile/);
    for (const t of [S.discordHint, S.telegramBody, S.updatesHint]) expect(text).toContain(textOf(t));
  });

  it("summarises the choices on Done", () => {
    const html = render({ initialState: at("done", { locale: "sv", skipAi: true, company: "skipped" }) });
    const text = textOf(html);
    expect(text).toContain("Svenska");
    expect(text).toContain(S.sumNone);
    expect(text).toContain(S.onBasic);
    expect(text).toContain(S.finish);
    expect(text).not.toContain(S.back);
  });
});
