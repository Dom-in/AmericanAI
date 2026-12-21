/** What counts as connected on "Connect an AI", and that another account can always be added. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { ProviderAccount, ProviderDescriptor } from "@/lib/api";
import type { ChatGptPlanAccount } from "@/lib/api-chatgpt";
import type { VendorSignInView } from "@/lib/api-vendor-sign-in";
import { chatgptKey } from "@/features/chatgpt-sign-in/useChatGptAccounts";
import { queryKeys } from "@/lib/events";
import { signIn } from "@/features/first-run/fixtures.test-data";
import { AccountsPage } from "./AccountsPage";

const PLAN = { state: "signed_in" as const, billing: "plan" as const, ends_at: null };
const first = signIn({ account: PLAN, in_use: true });
const plan: ChatGptPlanAccount = { account_id: "p1", email: "a@example.com", active: true, state: "ready", background_use: false, show_welcome: false, connected_at: "2026-12-20T10:00:00Z" };

function page(claude: VendorSignInView, plans: ChatGptPlanAccount[] = [], rows: ProviderAccount[] = [], catalog: ProviderDescriptor[] = []) {
  const client = new QueryClient();
  client.setQueryData(queryKeys.accounts, rows);
  client.setQueryData(queryKeys.catalog, catalog);
  client.setQueryData(queryKeys.models, []);
  client.setQueryData([...queryKeys.extAgents, "vendor-sign-in", claude.agent_id], claude);
  client.setQueryData(chatgptKey, plans);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, createElement(AccountsPage))));
}
const count = (html: string) => /section-count num">(\d+)</.exec(html)?.[1];

describe("AccountsPage", () => {
  it("shows a Claude sign-in as connected without any API key, with ways to add more", () => {
    const html = page(first);
    expect(html).toContain("Connected");
    expect(count(html)).toBe("1");
    expect(html).toContain("Connect another");
    for (const text of ["Continue with ChatGPT", "An AI on this PC", "A key from an AI service", "No key yet?"]) expect(html).toContain(text);
    expect(html).toContain("<span>Add account</span>");
    expect(html).not.toContain("Continue with Claude");
    expect(html).not.toContain("Try practice mode");
  });

  it("offers another ChatGPT account once one is there, and says one is used at a time", () => {
    const html = page(signIn({ in_use: false, account: { state: "signed_out" } }), [plan]);
    expect(html).toContain("Another ChatGPT account");
    expect(html).toContain("one at a time");
    expect(html).toContain("Continue with Claude");
  });

  it("lists a ChatGPT account OpenAI refuses, but does not count it", () => {
    const row = { id: "p1", provider: "chat_gpt_plan", display_name: "ChatGPT plan", enabled: true, health: { status: "unavailable", last_error_kind: "auth", last_error: "x (subscription_sharing_user_not_eligible)" } } as unknown as ProviderAccount;
    const descriptor = { kind: "chat_gpt_plan", name: "ChatGPT plan" } as unknown as ProviderDescriptor;
    const html = page(signIn({ in_use: false, account: { state: "signed_out" } }), [{ ...plan, state: "not_eligible" }], [row], [descriptor]);
    expect(count(html)).toBe("0");
    expect(html).toContain("Get a free key");
    expect(html).toContain("OpenAI does not let this ChatGPT account be used here");
    expect(html).not.toContain("Enter the key");
    expect(html).toContain("Choose how to connect");
  });

  it("starts with the ways to connect while nothing is connected", () => {
    const html = page(signIn({ in_use: false, account: { state: "signed_out" } }));
    expect(count(html)).toBeUndefined();
    expect(html).toContain("Choose how to connect");
    expect(html).toContain("Try practice mode");
  });
});
