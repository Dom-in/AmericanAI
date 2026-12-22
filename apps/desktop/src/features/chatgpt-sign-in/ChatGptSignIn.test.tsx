import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ChatGptPlanAccount, ChatGptPlanState } from "@/lib/api-chatgpt";
import { LOCALES, loadLocale, messagesOf, type Locale } from "@/lib/i18n";
import { PlanNote } from "./ChatGptPlanNote";
import { ChatGptCard, type CardProps } from "./ChatGptSignIn";
import { isLocked } from "./planAccount";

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
  it("offers Continue with ChatGPT, takes no input and names the plans OpenAI lists", () => {
    const out = card();
    expect(out).toContain("Continue with ChatGPT");
    expect(out).toContain("Go, Plus, Pro and Business");
    expect(out).toContain("A free account usually does not work here; OpenAI decides.");
    expect(out).not.toContain("<input");
  });

  it("shows the plan in use, with employees off by default", () => {
    const out = inState("ready");
    for (const text of ["one@example.com", "Using ChatGPT plan", "Manage usage", "Let your employees use it"]) expect(out).toContain(text);
    expect(out).toContain('aria-checked="false"');
    expect(out).not.toContain("Continue with ChatGPT");
  });

  it("says a limit and a refused plan plainly, without a reset time", () => {
    const limit = inState("limit_reached");
    expect(limit).toContain("Usage limit reached");
    expect(limit).toContain("does not say when");
  });

  it("never leads a refused account back into the sign-in, and says what works instead", () => {
    const otherWays = { onFreeKey: nothing, onLocal: nothing };
    for (const state of ["not_eligible", "refused_here"] as const) {
      const accounts = [account({ state })];
      const out = card({ accounts, otherWays });
      expect(out).toContain("OpenAI does not let");
      for (const text of ["Get a free key", "Use an AI on this PC", "Use another account", "or Claude"]) expect(out).toContain(text);
      for (const html of [out, card({ accounts, compact: true })]) {
        expect(html).toContain("What works instead");
        expect(html).toContain("Use another account");
        for (const text of ["Continue with ChatGPT", "Try again", "Let your employees use it", "Manage usage"]) expect(html).not.toContain(text);
      }
    }
  });

  it("says that a free account usually gets no permission for a plan, with other ways", () => {
    const out = inState("plan_not_allowed", false);
    expect(out).toContain("With a free account it usually stays this way.");
    expect(out).toContain("What works instead");
  });

  it("asks to sign in again when signed out or not allowed", () => {
    for (const state of ["signed_out", "plan_not_allowed"] as const) expect(inState(state, false)).toContain("Continue with ChatGPT");
  });

  it("waits for the browser and can be cancelled", () => {
    const out = card({ waiting: true });
    expect(out).toContain("Finish signing in in your browser");
    expect(out).toContain("Cancel");
  });

  it("offers no other account at a limit, and says why", () => {
    const accounts = [account({ state: "limit_reached" }), account({ account_id: "a2", email: "two@example.com", active: false }), account({ account_id: "a3", active: false, state: "signed_out" })];
    const out = card({ accounts });
    expect(out).toContain("OpenAI does not allow switching accounts to get around a limit.");
    for (const text of ["Use this account", "Use another account", "Sign in again", "Continue with ChatGPT"]) expect(out).not.toContain(text);
  });

  it("counts a limit of the account in use, or of any when none is in use", () => {
    const limited = account({ state: "limit_reached", active: false });
    const other = account({ account_id: "a2", active: false });
    // An account that is not in use keeps its last state for good: it must not lock the rest.
    expect(card({ accounts: [{ ...other, active: true }, limited] })).toContain("Use this account");
    // Switching the limited one off opens no way to the other; only the limited one can be used again.
    expect(card({ accounts: [limited, other] }).match(/Use this account/g)).toHaveLength(1);
    expect([limited, other].map((a) => isLocked(a, [limited, other]))).toEqual([false, true]);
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
