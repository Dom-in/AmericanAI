import { describe, expect, it } from "vitest";
import { DEFAULT_EXTRAS, EMPTY_CONNECTIONS, advanceProblem, canAdvance, connectedCount, connectedLocal, connectedSignIn, initialState, isOpenableUrl, pickLocale, reducer, result, summaryRows } from "./logic";
import { DEFAULT_LOCALES, S, SIGN_IN_VENDORS } from "./strings";
import type { Connections, FirstRunState } from "./types";

const at = (step: FirstRunState["step"], extra: Partial<FirstRunState> = {}): FirstRunState => ({ ...initialState(), step, ...extra });
const conn = (c: Partial<Connections>): Connections => ({ ...EMPTY_CONNECTIONS, ...c });

describe("defaults", () => {
  it("Discord presence and automatic update checks start on", () => {
    expect(DEFAULT_EXTRAS).toEqual({ discordPresence: true, autoCheckUpdates: true });
    expect(initialState().extras).toEqual(DEFAULT_EXTRAS);
    expect(initialState().extras).not.toBe(DEFAULT_EXTRAS);
  });

  it("offers the required languages by native name", () => {
    const codes = DEFAULT_LOCALES.map((l) => l.code);
    for (const c of ["en", "pl", "sv", "de", "es", "fr", "uk", "pt-BR"]) expect(codes).toContain(c);
    expect(DEFAULT_LOCALES.find((l) => l.code === "pl")?.nativeName).toBe("Polski");
  });

  it("only offers sign-in for vendors whose terms allow it", () => {
    expect(SIGN_IN_VENDORS.map((v) => v.vendor)).toEqual(["claude_code", "antigravity"]);
    for (const v of SIGN_IN_VENDORS) expect(isOpenableUrl(v.installUrl)).toBe(true);
  });

  it("never calls Claude Code free", () => {
    const claude = SIGN_IN_VENDORS.find((v) => v.vendor === "claude_code")!;
    expect(claude.plan.toLowerCase()).not.toContain("free");
    expect(claude.plan).toContain("paid");
  });
});

describe("reducer", () => {
  it("moves forward and back within the steps", () => {
    let s = initialState();
    s = reducer(s, { type: "back" });
    expect(s.step).toBe("language");
    for (const step of ["connect", "company", "extras", "done", "done"] as const) {
      s = reducer(s, { type: "next" });
      expect(s.step).toBe(step);
    }
    expect(reducer(s, { type: "back" }).step).toBe("extras");
  });

  it("sets locale, skip, company and patches extras", () => {
    let s = initialState();
    s = reducer(s, { type: "locale", code: "pl" });
    s = reducer(s, { type: "skipAi", value: true });
    s = reducer(s, { type: "company", value: "wizard" });
    s = reducer(s, { type: "extras", patch: { discordPresence: false } });
    expect(s).toMatchObject({ locale: "pl", skipAi: true, company: "wizard", extras: { discordPresence: false, autoCheckUpdates: true } });
    expect(reducer(s, { type: "goto", step: "done" }).step).toBe("done");
  });
});

describe("connections", () => {
  const c = conn({
    apiKeys: 2,
    signIn: [
      { vendor: "claude_code", install: "installed", signedIn: true },
      { vendor: "antigravity", install: "installed", signedIn: null },
    ],
    local: [
      { runtime: "ollama", running: true, models: 3 },
      { runtime: "lm_studio", running: true, models: 0 },
    ],
  });

  it("counts only usable options", () => {
    expect(connectedSignIn(c)).toEqual(["claude_code"]);
    expect(connectedLocal(c)).toEqual(["ollama"]);
    expect(connectedCount(c)).toBe(3);
    expect(connectedCount(EMPTY_CONNECTIONS)).toBe(0);
  });

  it("does not count a missing app as signed in", () => {
    expect(connectedSignIn(conn({ signIn: [{ vendor: "antigravity", install: "missing", signedIn: true }] }))).toEqual([]);
  });
});

describe("canAdvance", () => {
  it("needs a connection or an explicit skip on Connect", () => {
    expect(canAdvance(at("connect"), EMPTY_CONNECTIONS)).toBe(false);
    expect(advanceProblem(at("connect"), EMPTY_CONNECTIONS)).toBe(S.needOne);
    expect(canAdvance(at("connect", { skipAi: true }), EMPTY_CONNECTIONS)).toBe(true);
    expect(canAdvance(at("connect"), conn({ apiKeys: 1 }))).toBe(true);
    expect(advanceProblem(at("connect"), conn({ apiKeys: 1 }))).toBeNull();
  });

  it("needs a company choice, and stops on Done", () => {
    expect(canAdvance(at("company"), EMPTY_CONNECTIONS)).toBe(false);
    expect(canAdvance(at("company", { company: "skipped" }), EMPTY_CONNECTIONS)).toBe(true);
    expect(canAdvance(at("language"), EMPTY_CONNECTIONS)).toBe(true);
    expect(canAdvance(at("extras"), EMPTY_CONNECTIONS)).toBe(true);
    expect(canAdvance(at("done"), EMPTY_CONNECTIONS)).toBe(false);
  });
});

describe("pickLocale", () => {
  it("keeps an offered locale, falls back by base language, then English", () => {
    expect(pickLocale(DEFAULT_LOCALES, "sv")).toBe("sv");
    expect(pickLocale(DEFAULT_LOCALES, "pt-PT")).toBe("pt-BR");
    expect(pickLocale(DEFAULT_LOCALES, "ja")).toBe("en");
    expect(pickLocale(DEFAULT_LOCALES, undefined)).toBe("en");
    expect(pickLocale([{ code: "pl", nativeName: "Polski" }], "ja")).toBe("pl");
    expect(pickLocale([], undefined)).toBe("en");
  });
});

describe("result and summary", () => {
  it("records a skipped AI and company", () => {
    const r = result(at("done", { locale: "pl" }), EMPTY_CONNECTIONS);
    expect(r).toEqual({ locale: "pl", connected: { apiKeys: 0, signIn: [], local: [] }, skippedAi: true, company: "skipped", extras: DEFAULT_EXTRAS });
    const rows = Object.fromEntries(summaryRows(r, DEFAULT_LOCALES));
    expect(rows[S.sumLanguage]).toBe("Polski");
    expect(rows[S.sumAi]).toBe(S.sumNone);
    expect(rows[S.sumCompany]).toBe(S.sumSkipped);
    expect(rows[S.sumDiscord]).toBe(S.onBasic);
    expect(rows[S.sumUpdates]).toBe(S.autoCheck);
  });

  it("lists every connected option", () => {
    const c = conn({ apiKeys: 1, signIn: [{ vendor: "antigravity", install: "installed", signedIn: true }], local: [{ runtime: "lm_studio", running: true, models: 1 }] });
    const r = result(at("done", { company: "wizard", extras: { discordPresence: false, autoCheckUpdates: false } }), c);
    expect(r.skippedAi).toBe(false);
    const rows = Object.fromEntries(summaryRows(r, DEFAULT_LOCALES));
    expect(rows[S.sumAi]).toBe("1 API key, Antigravity, LM Studio");
    expect(rows[S.sumCompany]).toBe(S.sumWizard);
    expect(rows[S.sumDiscord]).toBe(S.off);
    expect(rows[S.sumUpdates]).toBe(S.manualCheck);
  });
});

describe("isOpenableUrl", () => {
  it("allows only http(s)", () => {
    expect(isOpenableUrl("https://example.com")).toBe(true);
    expect(isOpenableUrl("javascript:alert(1)")).toBe(false);
    expect(isOpenableUrl("file:///c:/x")).toBe(false);
    expect(isOpenableUrl("not a url")).toBe(false);
  });
});
