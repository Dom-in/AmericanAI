/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { AccountDetails } from "./AccountDetails";
import { AccountDialog } from "./AccountDialog";
import { ACCOUNTS, ALIBABA, ANTHROPIC, AZURE, CLOUDFLARE, GROQ, NOW, OLLAMA, OPENROUTER, PROVIDERS, pendingApi } from "./fixtures.test-data";
import { DashboardBody, ProviderDashboard } from "./ProviderDashboard";
import type { ProviderAccount, ProviderInfo, VendorLoginStatus } from "./types";

const run = async () => true;

function dashboard(extra: Partial<Parameters<typeof DashboardBody>[0]> = {}) {
  return renderToStaticMarkup(createElement(DashboardBody, { api: pendingApi, providers: PROVIDERS, initialAccounts: ACCOUNTS, externalAgents: [], now: NOW, ...extra }));
}

function details(provider: ProviderInfo, account: ProviderAccount, extra: Partial<Parameters<typeof AccountDetails>[0]> = {}) {
  return renderToStaticMarkup(createElement(AccountDetails, { api: pendingApi, provider, account, now: NOW, onEdit: () => {}, onRemove: () => {}, run, ...extra }));
}

function dialog(provider: ProviderInfo, account: ProviderAccount | null = null, initialLoginStatus?: VendorLoginStatus) {
  return renderToStaticMarkup(createElement(AccountDialog, { api: pendingApi, provider, account, onClose: () => {}, onSaved: () => {}, onInstallPrereq: () => {}, initialLoginStatus }));
}

const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"');

describe("ProviderDashboard", () => {
  it("shows only a loading state until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(ProviderDashboard, { api: pendingApi }));
    expect(html).toContain('aria-label="Loading"');
    expect(html).toContain(">AI accounts<");
    expect(html).toContain("Connect the AI accounts, subscriptions and local models your companies can use.");
    expect(html).not.toContain("pd-card");
  });
});

describe("DashboardBody", () => {
  it("groups providers as Cloud, Aggregators, Local", () => {
    const html = dashboard();
    const order = ["Online AI services", "Aggregators", "Local"].map((h) => html.indexOf(`>${h}</h2>`));
    expect(order.every((i) => i >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
  });

  it("explains API key versus subscription", () => {
    const text = textOf(dashboard());
    expect(text).toContain("An API key, not your chat subscription");
    expect(text).toContain("Sign in with your account");
    expect(text).toContain("never sees your password or login token");
  });

  it("shows status, connection count and status page per provider", () => {
    const text = textOf(dashboard());
    expect(text).toContain("Anthropic Cloud Connected, needs attention 3 connections Status page");
    expect(text).toContain("Groq Cloud Not connected No connections");
    expect(dashboard()).toContain('href="https://groqstatus.example.test"');
  });

  it("warns where a subscription can't be used, and points to sign-in where allowed", () => {
    const text = textOf(dashboard());
    expect(text).toContain("Not with an API key. A Claude.ai consumer subscription does not include API access");
    expect(text).toContain("Subscriptions can't be used. The Coding Plan cannot be used with this app.");
    expect(text).toContain("Not allowed by Alibaba Cloud Model Studio's terms.");
  });

  it("shows documented billing with source and checked date", () => {
    const html = dashboard();
    expect(textOf(html)).toContain("Free tier: 50 requests/day, a promotion that can end. Source checked 18 Dec 2026");
    expect(html).toContain('href="https://example.test/groq-billing"');
  });

  it("lists accounts by priority with health, kind and arrows", () => {
    const text = textOf(dashboard());
    expect(text.indexOf("Work key")).toBeLessThan(text.indexOf("Personal key"));
    expect(text).toContain("Rate limited until 14:05");
    expect(text).toContain("Out of credits");
    expect(dashboard()).toContain('aria-label="Move Personal key up"');
    // Positions are spoken as "Position 1"; the end buttons stay focusable but say they do nothing.
    expect(dashboard()).toContain('<span class="sr-only">Position </span>1');
    expect(dashboard()).toMatch(/aria-label="Move Work key up"[^>]*aria-disabled="true"|aria-disabled="true"[^>]*aria-label="Move Work key up"/);
    expect(dashboard()).not.toMatch(/<button[^>]*aria-label="Move [^"]*"[^>]*disabled=""/);
    expect(text).toContain("My Pro plan Signed in");
  });

  it("shows the vendor app's sign-in state", () => {
    const html = dashboard({ externalAgents: [{ agent_id: "claude-code", provider: "anthropic", app_name: "Claude Code", installed: false, version: null, login: "not_signed_in", usage: null }] });
    expect(textOf(html)).toContain("Sign in with your account through Claude Code: App not installed");
    expect(textOf(dashboard({ externalAgents: null }))).toContain("Could not check which AI apps are installed on this computer.");
  });

  it("offers the fallback editor only when wired", () => {
    expect(dashboard()).not.toContain("Backup order for each employee");
    expect(dashboard({ onOpenFallback: () => {} })).toContain("Backup order for each employee");
  });

  it("filters nothing out on an empty search and opens an account's details", () => {
    const html = dashboard({ initialExpanded: "work" });
    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain("pd-details");
  });
});

describe("AccountDetails", () => {
  const work = ACCOUNTS[0]!;

  it("says when remaining credits are not available and rate limits not published", () => {
    const text = textOf(details(ANTHROPIC, work, { initialLimits: { source: "none", windows: [], observed_at: null, source_url: null } }));
    expect(text).toContain("Remaining credits This AI service does not show it");
    expect(text).toContain("Rate limits Not published");
  });

  it("shows a balance only from the provider's API", () => {
    const html = details(OPENROUTER, ACCOUNTS[2]!, { initialBalance: { kind: "balance", remaining: 3.2, currency: "USD", fetched_at: NOW.toISOString() } });
    expect(textOf(html)).toContain("$3.20 left");
    expect(textOf(details(OPENROUTER, ACCOUNTS[2]!))).toContain("Remaining credits Checking");
  });

  it("spells out the test cost", () => {
    expect(textOf(details(GROQ, account("g")))).toContain("This sends a small paid request");
    expect(textOf(details(ANTHROPIC, work))).toContain("This AI service may or may not charge for it");
  });

  it("shows the cap, models with toggles and token limits", () => {
    const html = details(ANTHROPIC, work);
    const text = textOf(html);
    expect(text).toContain("$40.00 of $50.00 this month");
    expect(html).toContain("pd-bar-warn");
    expect(text).toContain("1 of 2 enabled");
    expect(html).toContain('aria-label="Use Big One"');
    // The cap and token inputs point at their hints; the switch name does not flip with its state.
    const cap = html.match(/<input[^>]*aria-label="Monthly spending cap in US dollars"[^>]*>/)![0];
    const capHint = cap.match(/aria-describedby="([^"]+)"/)![1]!;
    expect(html).toContain(`id="${capHint}">The app stops`);
    expect(html).toMatch(/<input[^>]*aria-label="Max tokens per request for Big One"[^>]*aria-describedby="[^"]+"/);
    expect(html).not.toMatch(/aria-label="(Enable|Disable) /);
    expect(html).not.toContain('role="alert"');
    expect(html).toContain('aria-label="Max tokens per request for Big One"');
    expect(html).toContain('value="4000"');
    expect(text).toContain("not in the latest listing");
  });

  it("has no spending cap editor for a sign-in connection", () => {
    const html = details(ANTHROPIC, ACCOUNTS[4]!);
    expect(textOf(html)).toContain("Billed by your subscription");
    expect(html).not.toContain("Monthly spending cap in US dollars");
    expect(textOf(html)).toContain("through Claude Code. It counts towards your plan's usage limits.");
  });
});

describe("AccountDialog", () => {
  it("offers the connection kinds and a password field for the key", () => {
    const html = dialog(ANTHROPIC);
    expect(textOf(html)).toContain("How to connect API key");
    expect(textOf(html)).toContain("Sign in with your account");
    expect(html).toMatch(/type="password"[^>]*name="pd-api-key"|name="pd-api-key"[^>]*type="password"/);
    expect(html).not.toContain("Address (URL)");
    expect(html).not.toContain("Deployment names");
  });

  it("disables a sign-in the vendor's terms forbid, with the reason", () => {
    const html = dialog(ALIBABA);
    expect(html).toMatch(/<input type="radio" disabled=""[^>]*value="subscription"/);
    expect(textOf(html)).toContain("Not allowed by Alibaba Cloud Model Studio's terms.");
    expect(textOf(html)).toContain("Site");
    expect(html).not.toContain("Address (URL)");
  });

  it("shows per-provider fields, and no input the gateway would not store", () => {
    const azure = dialog(AZURE);
    expect(textOf(azure)).toContain("Deployment names are not stored with the connection yet.");
    expect(azure).not.toContain("<textarea");
    expect(azure).toContain("Address (URL)");
    expect(dialog(CLOUDFLARE)).toContain("Cloudflare account id");
    expect(dialog(CLOUDFLARE)).not.toContain("Address (URL)");
    const local = dialog(OLLAMA);
    expect(local).not.toContain("pd-api-key");
    expect(local).not.toContain("How to connect");
    expect(local).not.toContain("Monthly spending cap");
  });

  it("keeps the key field empty when editing", () => {
    const html = dialog(ANTHROPIC, ACCOUNTS[0]!);
    expect(html).toContain("Replace API key");
    expect(html).toMatch(/name="pd-api-key"(?![^>]*value=)/);
    expect(html).not.toContain("How to connect");
  });
});

describe("AccountDialog sign-in", () => {
  // Rendered with the sign-in option pre-selected through an existing sign-in connection.
  const plan = ACCOUNTS[4]!;
  const status = (state: VendorLoginStatus["state"]): VendorLoginStatus => ({ state, checked_at: NOW.toISOString(), message: null });

  it("promises the vendor's own sign-in and shows the status", () => {
    const text = textOf(dialog(ANTHROPIC, plan, status("signed_in")));
    expect(text).toContain("Uses Anthropic's own app (Claude Code); you sign in on Anthropic's website; AmericanAI never sees your password or login token.");
    expect(text).toContain("Signed in");
    expect(text).not.toContain("Signed in as");
    expect(text).toContain("Sign in again");
  });

  it("offers Install app when the vendor's app is missing", () => {
    const html = dialog(ANTHROPIC, plan, status("app_not_installed"));
    expect(textOf(html)).toContain("App not installed");
    expect(textOf(html)).toContain("Install app");
    expect(html).not.toContain("pd-api-key");
  });

  it("shows a sign-in the vendor's terms no longer allow", () => {
    const text = textOf(dialog(ANTHROPIC, plan, status("not_allowed")));
    expect(text).toContain("Not allowed by the company's terms");
  });

  it("shows Not signed in with a Sign in button", () => {
    const text = textOf(dialog(ANTHROPIC, plan, status("not_signed_in")));
    expect(text).toContain("Not signed in");
    expect(text).toMatch(/Sign in(?! again)/);
  });
});

function account(id: string): ProviderAccount {
  return { ...ACCOUNTS[0]!, id, provider: "groq", display_name: id, models: [] };
}

describe("provider dashboard in Polish", () => {
  afterEach(() => setLocale("en"));

  it("renders translated text with no missing keys", async () => {
    const account = ACCOUNTS[0]!;
    const provider = PROVIDERS.find((p) => p.kind === account.provider) ?? ANTHROPIC;
    const render = () => [dashboard(), details(provider, account), dialog(ANTHROPIC)];
    const en = render();
    await setLocale("pl");
    const pl = render();
    pl.forEach((html, i) => {
      expect(html).not.toBe(en[i]);
      expect(html).not.toMatch(/providerDashboard\.\w/);
    });
  });
});
