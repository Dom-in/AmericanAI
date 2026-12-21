/** GitHub's Marketplace page and what disconnecting it says, rendered to static markup. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import catalogue from "../../../../../../crates/aai-app/data/apps.json";
import { DisconnectEffectsView } from "@/features/github-account/DisconnectEffects";
import { GitHubMoved } from "@/features/github-account/GitHubMoved";
import type { AppCard, AppConnectionView, AppEntry } from "@/lib/api-apps";
import { gitAccountsKey, type GitAccount } from "@/lib/api-github-account";
import { queryKeys } from "@/lib/events";
import { AppDetailView } from "./AppDetail";
import { AppsListView } from "./AppsList";
import { isAppConnectedIn } from "./links";

const app = catalogue.apps.find((a) => a.id === "github") as unknown as AppEntry;
const card = (over: Partial<AppCard> = {}): AppCard => ({ app, support: "supported", signed_in: false, connection: null, ...over });
const account: GitAccount = { id: "a1", provider: "github", display_name: "octo-owner", auth_kind: "personal_access_token", base_url: null, login: "octo-owner", has_token: true, enabled: true, created_at: "2026-12-20T10:00:00Z", updated_at: "2026-12-20T10:00:00Z" };
const tools = (git_account: string | null): AppConnectionView => ({ app_id: "github", server_id: "s1", scope: { kind: "company", company_id: "c1" }, git_account, connected_at: "2026-12-20T10:00:00Z", server_present: true, launch: null, tools: [], added_write_tools: [], needs_review: false, workforce: "not_approved", open_to_employees: false, permission: "mcp.github", last_error: null });

function render(el: ReactElement, accounts: GitAccount[], repositories = 0): string {
  const client = new QueryClient();
  client.setQueryData(gitAccountsKey, accounts);
  client.setQueryData([...queryKeys.repositories, "github-app"], Array.from({ length: repositories }, (_, n) => ({ repository_id: `r${n}` })));
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, el)));
}
const page = (c: AppCard, accounts: GitAccount[], repositories = 0) => render(createElement(AppDetailView, { card: c, backTo: "/", onConnect: () => {} }), accounts, repositories);

describe("GitHub's page", () => {
  it("before connecting: says it is optional, offers one way to connect and asks for no second key", () => {
    const html = page(card(), []);
    expect(html).toContain("GitHub is optional.");
    expect(html.match(/Connect GitHub</g)).toHaveLength(1);
    expect(html).toContain("Connect GitHub first.");
    expect(html).not.toContain('href="/repositories"');
    expect(html).not.toContain("personal access token");
  });

  it("connected: the account, what it adds with links, and tools nobody has yet", () => {
    const html = page(card({ signed_in: true }), [account], 2);
    for (const text of ["octo-owner", "Check access", "Replace token", "Disconnect", "2 repositories connected.", "Pull requests", "Give employees GitHub tools", "Who may use it"]) expect(html).toContain(text);
    for (const to of ["/repositories", "/workflows", "/marketplace/apps/discord-updates"]) expect(html).toContain(`href="${to}"`);
  });

  it("tools on the connected account: one connection, and taking them away is not disconnecting GitHub", () => {
    const html = page(card({ signed_in: true, connection: tools("a1") }), [account]);
    expect(html).toContain("Take the tools away");
    expect(html).not.toContain("a key of their own");
    expect(html).toContain("Test the connection");
    expect(html).toContain("only in repositories connected to the employee&#x27;s own company");
  });

  it("tools connected before this with their own key stay and can be joined to the account", () => {
    const html = page(card({ signed_in: true, connection: tools(null) }), [account]);
    expect(html).toContain("a key of their own");
    expect(html).toContain("Use the connected account");
    // Beside the button: what each of the two keys reaches.
    expect(html).toContain("employees reach everything that key can open");
    expect(html).toContain("also those of your other companies");
    expect(page(card({ connection: tools(null) }), [])).not.toContain("Use the connected account");
  });
});

describe("one connection everywhere", () => {
  it("counts as connected in the list and for skills once the account is there", () => {
    const list = (c: AppCard) => render(createElement(AppsListView, { data: { checked: "x", apps: [c] }, error: null, loading: false, query: "", category: null }), []);
    expect(list(card())).toContain(">Connect<");
    expect(list(card({ signed_in: true }))).toContain(">Connected<");
    expect(isAppConnectedIn({ checked: "x", apps: [card()] }, "github")).toBe(false);
    expect(isAppConnectedIn({ checked: "x", apps: [card({ signed_in: true })] }, "github")).toBe(true);
  });

  it("AI accounts mentions GitHub only to someone who connected it there", () => {
    expect(render(createElement(GitHubMoved), [])).toBe("");
    expect(render(createElement(GitHubMoved), [account])).toContain('href="/marketplace/apps/github"');
  });
});

describe("before disconnecting", () => {
  it("names what stops and what stays", () => {
    const html = render(createElement(DisconnectEffectsView, { use: { repositories: [{ full_name: "octo-owner/shop", folder: "D:\\Code\\shop" }], automations: ["Triage"], channels: ["News"], employee_tools: true } }), []);
    for (const text of ["octo-owner/shop", "Triage", "News", "Employees lose the GitHub tools.", "D:\\Code\\shop", "Employees keep working on everything that does not need GitHub."]) expect(html).toContain(text);
  });

  it("with nothing connected through it, nothing stops", () => {
    const html = render(createElement(DisconnectEffectsView, { use: { repositories: [], automations: [], channels: [], employee_tools: false } }), []);
    expect(html).not.toContain("This stops working");
    expect(html).toContain("This stays");
  });
});
