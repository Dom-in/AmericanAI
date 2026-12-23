/**
 * The Apps tab, rendered to static markup (vitest runs in node without a DOM
 * library): the list's loading, error, empty and featured states, an app's
 * page, and the connection panel.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { AppCard, AppConnectionView, AppEntry, AppsOverview } from "@/lib/api-apps";
import { AppDetailView } from "./AppDetail";
import { AppsListView } from "./AppsList";
import { ConnectionPanelView } from "./ConnectionPanel";
import * as skillAppLinks from "../skills/appLinks";
import { appCardLink, isAppConnected, isAppConnectedIn, useAppConnected } from "./links";
import { connectionStage, featuredApps, filterApps, needsSummary } from "./logic";
import { tab } from "./tab";

function html(el: ReactElement): string {
  const client = new QueryClient();
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, el)));
}

function text(el: ReactElement): string {
  return html(el)
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}

function app(over: Partial<AppEntry>): AppEntry {
  return {
    id: "github",
    name: "GitHub",
    publisher: "GitHub",
    provenance: "official",
    category: "coding",
    featured: true,
    version: "hosted",
    summary: "Repositories and issues.",
    description: "GitHub's official MCP server.",
    website: "https://github.com",
    privacy_url: null,
    source_url: "https://github.com/github/github-mcp-server",
    docs_url: null,
    license: "MIT",
    connect: { kind: "remote", url: "https://api.githubcopilot.com/mcp/", auth: { kind: "bearer", need: "token" } },
    needs: [{ id: "token", kind: "api_token", label: "GitHub personal access token", help_url: "https://github.com/settings/personal-access-tokens/new", hint: null }],
    capabilities: [
      { group: "Read repositories", access: "read" },
      { group: "Create issues", access: "write" },
    ],
    example_prompts: ["List the open issues."],
    price_note: "RivoBot does not charge for it.",
    subscription_note: null,
    ...over,
  };
}

const notion = app({
  id: "notion",
  name: "Notion",
  publisher: "Notion",
  category: "documents",
  featured: false,
  version: "2.7.0",
  summary: "Pages and databases.",
  connect: { kind: "local", runtime: "node", command: "npx", args: ["-y", "@notionhq/notion-mcp-server@2.7.0"], env: { NOTION_TOKEN: "token" } },
});
const slack = app({ id: "slack", name: "Slack", publisher: "Slack", category: "communication", featured: false, connect: { kind: "remote", url: "https://mcp.slack.com/mcp", auth: { kind: "oauth" } }, needs: [{ id: "oauth", kind: "oauth", label: "Sign in", help_url: null, hint: null }] });
const trello = app({ id: "trello", name: "Trello", publisher: "delorenj", provenance: "community", category: "productivity", featured: false });

function connection(over: Partial<AppConnectionView>): AppConnectionView {
  return {
    app_id: "github",
    server_id: "0190f000-0000-7000-8000-000000000009",
    scope: { kind: "company", company_id: "0190f000-0000-7000-8000-000000000001" },
    git_account: null,
    connected_at: "2026-12-19T10:00:00Z",
    server_present: true,
    launch: null,
    tools: [],
    added_write_tools: [],
    needs_review: false,
    workforce: "not_approved",
    open_to_employees: false,
    permission: "mcp.github",
    last_error: null,
    ...over,
  };
}

const cards: AppCard[] = [
  { app: app({}), support: "supported", signed_in: false, connection: null },
  { app: notion, support: "supported", signed_in: false, connection: null },
  { app: slack, support: "oauth_not_supported", signed_in: false, connection: null },
  { app: trello, support: "supported", signed_in: false, connection: null },
];
const overview: AppsOverview = { checked: "2026-12-19", apps: cards };
const listView = (over: Partial<Parameters<typeof AppsListView>[0]>) => createElement(AppsListView, { data: overview, error: null, loading: false, query: "", category: null, ...over });
const list = (over: Partial<Parameters<typeof AppsListView>[0]>) => text(listView(over));
const listHtml = (over: Partial<Parameters<typeof AppsListView>[0]>) => html(listView(over));

describe("the apps list", () => {
  it("shows the featured row from the data flag, then every other app once", () => {
    const out = list({});
    expect(out).toContain("Featured");
    expect(out).toContain("More apps");
    expect(out.indexOf("Featured")).toBeLessThan(out.indexOf("More apps"));
    expect(listHtml({}).match(/<article/g)).toHaveLength(cards.length);
    expect(out).toContain("Browser sign-in: not tried yet");
    expect(out).toContain("Community");
    expect(out).toContain("Needs an access key");
    expect(out).toContain("MCP Servers");
    expect(out).not.toMatch(/popular|downloads|installs|rating/i);
  });

  it("searches and filters by category, hiding the featured row", () => {
    const out = list({ query: "pages" });
    expect(out).not.toContain("Featured");
    expect(out).toContain("Notion");
    expect(out).not.toContain("Trello");
    expect(list({ category: "communication" })).toContain("Slack");
    expect(list({ query: "zzz" })).toContain("No app matches");
  });

  it("puts an app whose name was typed before apps that only mention it", () => {
    const aide = app({ id: "aide", name: "Aide", summary: "Works with Trello boards." });
    const found = filterApps([{ app: aide, support: "supported", signed_in: false, connection: null }, ...cards], "trello", null);
    expect(found.map((c) => c.app.id)).toEqual(["trello", "aide"]);
    const calls = app({ id: "calls", name: "Calls", summary: "Not like Slack." });
    const searched = list({ query: "slack", data: { checked: "x", apps: [{ app: calls, support: "supported", signed_in: false, connection: null }, cards[2]!] } });
    expect(searched.indexOf("by Slack")).toBeLessThan(searched.indexOf("Not like Slack."));
    expect(searched).not.toContain("Not ready yet");
  });

  it("keeps apps that cannot be connected yet in their own section at the end", () => {
    const out = list({});
    expect(out.indexOf("Trello")).toBeLessThan(out.indexOf("Not ready yet"));
    expect(out.indexOf("Not ready yet")).toBeLessThan(out.indexOf("Slack"));
    const slackOnly = list({ category: "communication" });
    expect(slackOnly).toContain("Not ready yet");
    expect(slackOnly).not.toContain("All apps");
    expect(list({ category: "coding" })).not.toContain("Not ready yet");
  });

  it("has an empty state, a loading state and an error state", () => {
    expect(list({ data: { checked: "x", apps: [] } })).toContain("No apps in this build");
    expect(list({ data: undefined, loading: true })).not.toContain("More apps");
    expect(list({ error: new Error("backend down") })).toContain("The apps could not be loaded");
    expect(list({ error: new Error("backend down") })).toContain("backend down");
  });

  it("marks connected apps", () => {
    const out = list({ data: { checked: "x", apps: [{ ...cards[0]!, connection: connection({}) }] } });
    expect(out).toContain("Connected");
  });
});

describe("an app's page", () => {
  it("says what it does, what agents can do, how to connect, what it needs, the price and the facts", () => {
    const out = text(createElement(AppDetailView, { card: { ...cards[0]!, app: app({ id: "linear" }) }, backTo: "/marketplace/apps", onConnect: () => {} }));
    for (const s of ["What it does", "What an agent can do", "Reads", "Writes", "How to connect", "What it needs from you", "GitHub personal access token", "Example requests", "Price", "does not by itself give API access", "Publisher", "Privacy policy Not published", "Licence MIT", "https://github.com/github/github-mcp-server"]) {
      expect(out).toContain(s);
    }
  });

  it("shows the exact command a local app runs", () => {
    const out = text(createElement(AppDetailView, { card: cards[1]!, backTo: "/", onConnect: () => {} }));
    expect(out).toContain("npx -y @notionhq/notion-mcp-server@2.7.0");
    expect(out).toContain("Install Node.js");
  });

  it("does not offer Connect for an OAuth-only server", () => {
    const out = text(createElement(AppDetailView, { card: cards[2]!, backTo: "/", onConnect: () => {} }));
    expect(out).toContain("can't be connected from here");
    expect(out).not.toMatch(/>\s*Connect\s*</);
  });
});

describe("the connection panel", () => {
  const panel = (c: AppConnectionView) =>
    text(createElement(ConnectionPanelView, { connection: c, onApproveLaunch: () => {}, onTest: () => {}, onAccept: () => {}, onDisconnect: () => {}, confirming: false, busy: false, error: null }));

  it("asks for the launch command first and gives nobody access", () => {
    const out = panel(connection({ launch: { required: true, approved: false, spec_hash: "h", command: "npx -y pkg@1", working_dir: null, env_names: ["NOTION_TOKEN"], approved_by: null, approved_at: null } }));
    expect(out).toContain("Approve this command");
    expect(out).toContain("npx -y pkg@1");
    expect(out).toContain("mcp.github");
  });

  it("flags new write tools and shows each tool's access", () => {
    const out = panel(
      connection({
        tools: [
          { name: "search", title: null, access: "read", access_source: "server_claim", enabled: false, requires_approval: true, approval: "pending_review" },
          { name: "delete_repo", title: null, access: "destructive", access_source: "nobody", enabled: false, requires_approval: true, approval: "pending_review" },
        ],
        added_write_tools: ["delete_repo"],
        needs_review: true,
      }),
    );
    expect(out).toContain("New tools that can change things");
    expect(out).toContain("delete_repo");
    expect(out).toContain("Destructive");
    expect(out).toContain("the server says");
    expect(out).toContain("Off until reviewed");
  });

  it("knows the next step", () => {
    expect(connectionStage(connection({ server_present: false }))).toBe("remove_needed");
    expect(connectionStage(connection({}))).toBe("test");
    expect(connectionStage(connection({ tools: [{ name: "a", title: null, access: "read", access_source: "owner", enabled: true, requires_approval: false, approval: "approved" }] }))).toBe("approve_for_employees");
  });
});

describe("helpers and the tab", () => {
  it("links other tabs to an app and tells whether it is connected", () => {
    expect(appCardLink("github")).toBe("/marketplace/apps/github");
    expect(isAppConnectedIn(undefined, "github")).toBeUndefined();
    expect(isAppConnectedIn(overview, "github")).toBe(false);
    expect(isAppConnectedIn({ checked: "x", apps: [{ ...cards[0]!, connection: connection({}) }] }, "github")).toBe(true);
  });

  it("is what the Skills tab uses to point at apps", () => {
    expect(skillAppLinks.appCardLink).toBe(appCardLink);
    expect(skillAppLinks.isAppConnected).toBe(isAppConnected);
    expect(skillAppLinks.useAppConnected).toBe(useAppConnected);
  });

  it("filters and summarises", () => {
    expect(filterApps(cards, "", "coding").map((c) => c.app.id)).toEqual(["github"]);
    expect(featuredApps(cards, "", null).map((c) => c.app.id)).toEqual(["github"]);
    expect(needsSummary(slack)).toBe("oauth");
    expect(needsSummary(app({ needs: [] }))).toBe("none");
  });

  it("registers the Apps tab with its categories", () => {
    expect(tab.id).toBe("apps");
    expect(tab.categories().map((c) => c.label)).toEqual(["Productivity", "Documents", "Design", "Research", "Data & Analytics", "Automation", "Coding", "Hosting & Databases", "Communication", "Customers & Sales", "Marketing & E-mail", "Finance", "Other"]);
  });
});

describe("the Discord bot's page", () => {
  it("sets the bot up on the page itself, not in Settings", () => {
    const bot = app({ id: "discord-bot", name: "Discord bot", provenance: "builtin", connect: { kind: "builtin", settings_path: "/marketplace/apps/discord-bot" } });
    const page = text(createElement(AppDetailView, { card: { app: bot, support: "builtin", signed_in: false, connection: null }, backTo: "/", onConnect: () => {} }));
    expect(page).toContain("Your Discord bot");
    expect(page).not.toContain("Open settings");
    expect(page).not.toContain("in Settings");
  });
});

describe("catalogue words on an app's page", () => {
  it("hides the version of a built-in app and says a hosted one in words", async () => {
    const { appVersion } = await import("./logic");
    expect(appVersion("built in")).toBeNull();
    expect(appVersion("hosted")).toEqual({ text: "Hosted service", mono: false });
    expect(appVersion("2.7.0")).toEqual({ text: "2.7.0", mono: true });
  });

  it("says the catalogue's licence sentences in the owner's words and keeps licence ids", async () => {
    const { appLicence } = await import("./logic");
    expect(appLicence("Part of RivoBot (AGPL-3.0-only)")).toEqual({ text: "Part of RivoBot (AGPL-3.0-only)", english: false });
    expect(appLicence("Proprietary hosted service (Slack terms)")).toEqual({ text: "Hosted service under Slack's terms", english: false });
    expect(appLicence("MIT")).toEqual({ text: "MIT", english: false });
    expect(appLicence("Hosted by Wikimedia (see its documentation page)").english).toBe(true);
  });
});
