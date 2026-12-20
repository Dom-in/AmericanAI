/** Rendering tests: vitest runs without a DOM, so these render to static markup. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ConnectForm } from "@/features/repositories/ConnectRepoDialog";
import { pendingApi } from "@/features/repositories/fixtures.test-data";
import { RepositoriesBody } from "@/features/repositories/RepositoriesScreen";
import type { AccountAccess, GitAccount, RightState } from "@/lib/api-github-account";
import { AccessReport, needsChange } from "./AccessReport";
import { GitHubAccountList } from "./GitHubAccounts";
import { TokenForm } from "./GitHubDialog";

const noop = () => {};
const render = (el: ReactElement) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, el));

const account = (over: Partial<GitAccount> = {}): GitAccount => ({
  id: "a1",
  provider: "github",
  display_name: "octo-owner",
  auth_kind: "personal_access_token",
  base_url: null,
  login: "octo-owner",
  has_token: true,
  enabled: true,
  created_at: "2026-12-20T10:00:00Z",
  updated_at: "2026-12-20T10:00:00Z",
  ...over,
});

const access = (states: [RightState, RightState, RightState], repos = 1): AccountAccess => ({
  token_kind: "fine_grained",
  repositories: Array.from({ length: repos }, (_, n) => ({ full_name: `octo-owner/r${n}`, private: true })),
  more: false,
  tried_on: "octo-owner/r0",
  rights: [
    { right: "contents", state: states[0] },
    { right: "pull_requests", state: states[1] },
    { right: "actions", state: states[2] },
    { right: "issues", state: "granted" },
    { right: "statuses", state: "granted" },
  ],
  checked_at: "2026-12-20T10:00:00Z",
});

describe("token form", () => {
  it("asks for the token in an uncontrolled password field", () => {
    const html = render(createElement(TokenForm, { busy: false, onBusy: noop, onConnected: noop }));
    const input = /<input[^>]*>/.exec(html)![0];
    expect(input).toContain('type="password"');
    expect(input).toContain('autoComplete="off"');
    // No `value`: React holds no copy of what was pasted.
    expect(input).not.toMatch(/\svalue=/);
  });

  it("explains every right it asks for", () => {
    const html = render(createElement(TokenForm, { busy: false, onBusy: noop, onConnected: noop }));
    for (const right of ["Contents, read and write", "Pull requests, read and write", "Actions, read only", "Issues, read only", "Commit statuses, read only", "Metadata, read only"]) expect(html).toContain(right);
  });
});

describe("access report", () => {
  it("names a missing right and how to set it", () => {
    const a = access(["granted", "missing", "granted"]);
    expect(needsChange(a)).toBe(true);
    const html = render(createElement(AccessReport, { access: a }));
    expect(html).toContain("Missing: set Pull requests to “Read and write”");
    expect(html).not.toContain("Missing: set Contents");
  });

  it("says when the rights were checked", () => {
    expect(render(createElement(AccessReport, { access: access(["granted", "granted", "granted"]) }))).toMatch(/Last checked: .*2026/);
  });

  it("does not call an unknown right granted or missing", () => {
    const a = access(["unknown", "granted", "granted"]);
    expect(needsChange(a)).toBe(false);
    expect(render(createElement(AccessReport, { access: a }))).toContain("Could not be checked");
  });

  it("says when the token reaches no repository, without a list of rights", () => {
    const a: AccountAccess = { ...access(["unknown", "unknown", "unknown"], 0), tried_on: null };
    expect(needsChange(a)).toBe(true);
    const html = render(createElement(AccessReport, { access: a }));
    expect(html).toContain("None yet.");
    expect(html).not.toContain("Open pull requests");
  });

  it("shortens a long list and counts the rest", () => {
    const html = render(createElement(AccessReport, { access: access(["granted", "granted", "granted"], 9) }));
    expect(html).toContain("octo-owner/r5");
    expect(html).not.toContain("octo-owner/r6");
    expect(html).toContain("and 3 more");
  });
});

describe("where connecting starts", () => {
  it("offers Connect GitHub on the accounts page, then each account's actions", () => {
    expect(render(createElement(GitHubAccountList, { accounts: [], onOpen: noop }))).toContain("Connect GitHub");
    const html = render(createElement(GitHubAccountList, { accounts: [account()], onOpen: noop }));
    for (const text of ["octo-owner", "Check access", "Replace token", "Disconnect", "Connect another"]) expect(html).toContain(text);
  });

  it("starts the empty Repositories screen with it when there is no account", () => {
    const addAccount = () => createElement("button", null, "ADD");
    const base = { api: pendingApi, repos: [], employees: [], onRepos: noop, onReload: noop, onInstallPrereq: noop, addAccount };
    const without = render(createElement(RepositoriesBody, { ...base, needsAccount: true }));
    expect(without).toContain("ADD");
    expect(without).not.toContain("Connect a repository");
    const withAccount = render(createElement(RepositoriesBody, { ...base, needsAccount: false }));
    expect(withAccount).not.toContain("ADD");
    expect(withAccount).toContain("Connect a repository");
  });

  it("offers it in the repository dialog instead of pointing to another screen", () => {
    const html = render(createElement(ConnectForm, { api: pendingApi, accounts: [account({ has_token: false })], onClose: noop, onConnected: noop, addAccount: createElement("button", null, "ADD") }));
    expect(html).toContain("ADD");
    expect(html).toContain("Connect GitHub first");
  });
});
