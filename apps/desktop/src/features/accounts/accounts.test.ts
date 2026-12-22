import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import type { HealthStatus, ProviderAccount, ProviderDescriptor } from "@/lib/api";
import { LOCALES, loadLocale, setLocale } from "@/lib/i18n";
import { AccountDialog } from "./AccountDialog";
import { AccountItem } from "./AccountItem";
import { ConnectWays } from "./ConnectWays";
import { accountState, nextStep, placeOf, stateTone } from "./state";

const CLOUD: ProviderDescriptor = { kind: "groq", name: "Groq", protocol: "open_ai_chat", default_base_url: "https://api.groq.example/v1", requires_api_key: true, local: false, notes: "Keys come from the console." };
const LOCAL: ProviderDescriptor = { ...CLOUD, kind: "ollama", name: "Ollama", default_base_url: "http://127.0.0.1:11434/v1", requires_api_key: false, local: true };

function account(status: HealthStatus = "healthy", extra: Partial<ProviderAccount> = {}): ProviderAccount {
  return {
    id: "acc-1",
    provider: "groq",
    display_name: "Work key",
    auth_method: "api_key",
    base_url: null,
    has_secret: true,
    account_group: null,
    priority: 100,
    enabled: true,
    monthly_limit_usd: null,
    default_model: null,
    health: { status, last_success_at: null, last_error_at: null, last_error_kind: null, last_error: null, consecutive_failures: 0, unavailable_until: null },
    created_at: "2026-12-01T00:00:00Z",
    updated_at: "2026-12-01T00:00:00Z",
    ...extra,
  };
}

const noop = () => {};
function item(a: ProviderAccount, descriptor = CLOUD, initiallyOpen = false) {
  return renderToStaticMarkup(createElement(AccountItem, { account: a, descriptor, modelCount: 3, testing: false, onTest: noop, onEdit: noop, onRemove: noop, onReset: noop, onToggle: noop, initiallyOpen }));
}
function ways(connected: boolean) {
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, createElement(ConnectWays, { connected, onEnterKey: noop, onFreeKey: noop, onPractice: noop }))));
}

// Loaded before the tests, so a slow machine does not time one out.
await Promise.all(LOCALES.map((l) => loadLocale(l.code)));
afterEach(() => setLocale("en"));

describe("accountState", () => {
  it("puts the owner's choice first, then a missing key, then the recorded health", () => {
    expect(accountState(account("unavailable", { enabled: false, has_secret: false }), CLOUD)).toBe("off");
    expect(accountState(account("healthy", { has_secret: false }), CLOUD)).toBe("needsKey");
    expect(accountState(account("healthy", { has_secret: false }), LOCAL)).toBe("ready");
    expect((["healthy", "degraded", "unavailable", "unknown"] as const).map((s) => accountState(account(s), CLOUD))).toEqual(["ready", "trouble", "down", "unchecked"]);
  });

  it("never shows an unchecked account as working", () => {
    expect(stateTone("unchecked")).toBe("neutral");
    expect(nextStep("unchecked", null)).toBe("test");
  });

  it("offers no step when there is nothing to do", () => {
    expect(nextStep("ready", null)).toBeNull();
    expect(nextStep("off", "auth")).toBeNull();
  });

  it("asks for a key, not another test, when the service refused the key", () => {
    expect(nextStep("down", "auth")).toBe("edit");
    expect(nextStep("down", "network")).toBe("test");
  });

  it("tells practice replies from a real AI", () => {
    expect(placeOf({ kind: "mock", local: true })).toBe("practice");
    expect(placeOf(LOCAL)).toBe("thisPc");
    expect(placeOf(CLOUD)).toBe("online");
  });

  it("puts a server at this computer's address on this PC, not online", () => {
    expect(placeOf(CLOUD, "http://127.0.0.1:8080/v1")).toBe("thisPc");
    expect(placeOf(CLOUD, "http://localhost:1234/v1")).toBe("thisPc");
    expect(placeOf(CLOUD, "https://api.example.com/v1")).toBe("online");
    expect(placeOf(CLOUD, "http://192.168.1.5:8080/v1")).toBe("online");
    expect(placeOf(CLOUD, null)).toBe("online");
  });
});

describe("AccountItem", () => {
  it("badges an account at 127.0.0.1 as on this PC, not online", () => {
    const html = item(account("healthy", { base_url: "http://127.0.0.1:8080/v1" }));
    expect(html).toContain("On this PC");
    expect(html).not.toContain(">Online<");
  });

  it("shows a working account as one line, with the rest closed", () => {
    const html = item(account());
    expect(html).toContain("Ready");
    expect(html).toContain("3 models");
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain("Remove account");
    expect(html).not.toContain("api.groq.example");
  });

  it("says what a test may cost beside every Test button", () => {
    for (const html of [item(account("unavailable")), item(account(), CLOUD, true)]) {
      const id = /aria-describedby="([^"]+)"/.exec(html)?.[1];
      expect(id).toBeTruthy();
      expect(html).toContain(`id="${id}"`);
      expect(html).toContain("This AI service may or may not charge for it");
    }
  });

  it("asks for a missing key instead of a test", () => {
    const html = item(account("unknown", { has_secret: false }));
    expect(html).toContain("Enter the key");
    expect(html).not.toContain(">Test<");
  });

  it("says under Details when the account last answered", () => {
    const a = account();
    const html = item({ ...a, health: { ...a.health, last_success_at: "2026-12-01T00:00:00Z" } }, CLOUD, true);
    expect(html).toContain("Last successful contact");
  });

  it("keeps every setting and action under Details", () => {
    const html = item(account("degraded", { monthly_limit_usd: 25, default_model: "llama", account_group: "Team" }), CLOUD, true);
    for (const text of ["API key stored", "https://api.groq.example/v1", "llama", "Team", "Clear the error and use it again", "Change", "Remove account", CLOUD.notes]) expect(html).toContain(text);
    expect(html).toContain("25");
  });
});

describe("AccountDialog", () => {
  const dialog = () =>
    renderToStaticMarkup(
      createElement(QueryClientProvider, { client: new QueryClient() }, createElement(AccountDialog, { catalog: [CLOUD, { ...CLOUD, kind: "chat_gpt_plan", name: "ChatGPT plan" }], account: null, models: [], onClose: noop, onAdded: noop, signIn: createElement("p", null, "SIGN-IN") })),
    );

  it("has the ChatGPT plan as a sign-in, not among the services that take a key", () => {
    expect(dialog()).toContain("Groq");
    expect(dialog()).not.toContain("ChatGPT plan");
    expect(dialog()).toContain("SIGN-IN");
  });
});

describe("ConnectWays", () => {
  it("offers every way, and practice mode only before the first account", () => {
    const first = ways(false);
    for (const text of ["An AI on this PC", "A key from an AI service", "No key yet?", "Try practice mode"]) expect(first).toContain(text);
    expect(ways(true)).not.toContain("Try practice mode");
  });

  it("has one main button at first, and none once something is connected", () => {
    expect(ways(false).match(/btn-primary/g)).toHaveLength(1);
    expect(ways(true)).not.toContain("btn-primary");
  });

  it("is translated in every language", async () => {
    const seen = new Set<string>();
    for (const { code } of LOCALES) {
      await setLocale(code);
      seen.add(ways(false));
    }
    expect(seen.size).toBe(LOCALES.length);
  });
});
