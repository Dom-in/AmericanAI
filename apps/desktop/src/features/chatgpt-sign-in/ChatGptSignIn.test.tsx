import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ChatGptPlanAccount, ChatGptPlanState } from "@/lib/api-chatgpt";
import { LOCALES, loadLocale, messagesOf, type Locale } from "@/lib/i18n";
import { PlanNote } from "./ChatGptPlanNote";
import { ChatGptCard, type CardProps } from "./ChatGptSignIn";

const account = (over: Partial<ChatGptPlanAccount> = {}): ChatGptPlanAccount => ({
  account_id: "a1",
  email: "one@example.com",
  active: true,
  state: "ready",
  background_use: false,
  show_welcome: false,
  connected_at: "2026-12-20T10:00:00Z",
  ...over,
});

const nothing = () => {};
const actions = { onSignIn: nothing, onCancel: nothing, onSignOut: nothing, onUse: nothing, onBackground: nothing, onManage: nothing };
const card = (props: Partial<CardProps> = {}) => renderToStaticMarkup(<ChatGptCard accounts={[]} {...actions} {...props} />).replaceAll("&#x27;", "'");
const inState = (state: ChatGptPlanState, active = true) => card({ accounts: [account({ state, active })] });

describe("ChatGptCard", () => {
  it("offers Continue with ChatGPT, takes no input and promises no plan", () => {
    const out = card();
    expect(out).toContain("Continue with ChatGPT");
    expect(out).toContain("OpenAI decides which plans work");
    expect(out).not.toContain("<input");
    expect(out).not.toMatch(/\bfree\b/i);
  });

  it("shows the plan in use, with employees off by default", () => {
    const out = inState("ready");
    for (const text of ["one@example.com", "Using ChatGPT plan", "Manage usage", "Let employees use it when you are away"]) expect(out).toContain(text);
    expect(out).toContain('aria-checked="false"');
    expect(out).not.toContain("Continue with ChatGPT");
  });

  it("says a limit and a refused plan plainly, without a reset time", () => {
    const limit = inState("limit_reached");
    expect(limit).toContain("Usage limit reached");
    expect(limit).toContain("does not say when");
    expect(inState("not_eligible")).toContain("OpenAI does not allow this account");
  });

  it("asks to sign in again when signed out or not allowed", () => {
    for (const state of ["signed_out", "plan_not_allowed"] as const) expect(inState(state, false)).toContain("Continue with ChatGPT");
  });

  it("waits for the browser and can be cancelled", () => {
    const out = card({ waiting: true });
    expect(out).toContain("Finish signing in in your browser");
    expect(out).toContain("Cancel");
  });

  it("uses one account at a time", () => {
    const accounts = [account(), account({ account_id: "a2", email: "two@example.com", active: false })];
    const out = card({ accounts });
    for (const text of ["two@example.com", "Use this account", "one ChatGPT account at a time"]) expect(out).toContain(text);
    expect(card({ accounts, compact: true })).not.toContain("two@example.com");
  });
});

describe("PlanNote", () => {
  it("names the plan and turns into the limit message", () => {
    const note = (state: ChatGptPlanState) => renderToStaticMarkup(<PlanNote account={account({ state })} onManage={nothing} />);
    expect(note("ready")).toContain("Using ChatGPT plan");
    expect(note("limit_reached")).toContain("Usage limit reached");
  });
});

describe("translations", () => {
  it("cover every text in every language", async () => {
    const keys = (code: Locale) => [...messagesOf(code).keys()].filter((k) => k.startsWith("chatgptSignIn.")).sort();
    const english = keys("en");
    expect(english.length).toBeGreaterThan(0);
    for (const { code } of LOCALES) {
      await loadLocale(code);
      expect(keys(code), code).toEqual(english);
    }
  });
});
