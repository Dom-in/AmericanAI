/** Forgejo accounts: what is checked before sending, and what the screens say. Static markup, no DOM. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { badLogin } from "@/features/pr-comments/logic";
import { PrCommentsForm } from "@/features/pr-comments/PrCommentsPanel";
import { CiWatchForm } from "@/features/repositories/SettingsTab";
import type { RepositoriesApi } from "@/features/repositories/types";
import type { AccountAccess, GitAccount } from "@/lib/api-github-account";
import { AccessReport } from "../github-account/AccessReport";
import { ForgejoAccountList } from "./ForgejoAccounts";
import { ForgejoTokenForm } from "./ForgejoDialog";
import { ForgejoPanel } from "./ForgejoPanel";
import { addressProblem, forgejoAccounts, NOT_FOR_FORGEJO, serverName, serverOf } from "./logic";

const noop = () => {};
const render = (el: ReactElement) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(QueryClientProvider, { client: new QueryClient() }, el)));

const account = (over: Partial<GitAccount> = {}): GitAccount => ({
  id: "f1",
  provider: "forgejo",
  display_name: "ada",
  auth_kind: "personal_access_token",
  base_url: "https://codeberg.org/api/v1",
  login: "ada",
  has_token: true,
  enabled: true,
  created_at: "2026-12-22T10:00:00Z",
  updated_at: "2026-12-22T10:00:00Z",
  ...over,
});

describe("forgejo logic", () => {
  it("finds the server of an account", () => {
    expect(serverOf("https://codeberg.org/api/v1")).toBe("https://codeberg.org");
    expect(serverOf("https://git.example.com/forgejo/api/v1/")).toBe("https://git.example.com/forgejo");
    expect(serverOf(null)).toBeNull();
    expect(serverName("https://codeberg.org/api/v1")).toBe("codeberg.org");
  });

  it("accepts https and only this computer over http, like the backend", () => {
    for (const ok of ["codeberg.org", "https://codeberg.org", "http://localhost:3000", "http://127.0.0.1:3000/", "http://[::1]:3000"]) expect(addressProblem(ok), ok).toBeNull();
    expect(addressProblem("  ")).toBe("empty");
    for (const bad of ["http://codeberg.org", "ftp://codeberg.org", "http://localhost.evil.test"]) expect(addressProblem(bad), bad).toBe("not_secure");
  });

  it("lists only Forgejo accounts", () => {
    expect(forgejoAccounts([account(), account({ id: "g", provider: "github" })]).map((a) => a.id)).toEqual(["f1"]);
  });

});

describe("forgejo screens", () => {
  it("asks for the server and keeps the token in an uncontrolled password field", () => {
    const html = render(createElement(ForgejoTokenForm, { busy: false, onBusy: noop, onConnected: noop }));
    const inputs = html.match(/<input[^>]*>/g)!;
    expect(inputs).toHaveLength(2);
    const token = inputs.find((i) => i.includes('type="password"'))!;
    expect(token).toContain('autoComplete="off"');
    expect(token).not.toMatch(/\svalue=/);
    for (const scope of ["Repository: Read and write", "Issue: Read and write", "User: Read"]) expect(html).toContain(scope);
    // Without a server there is no token page to open: switched off, with the reason.
    expect(html).toContain('aria-disabled="true"');
  });

  it("a replacement asks only for the token", () => {
    const html = render(createElement(ForgejoTokenForm, { replace: account(), busy: false, onBusy: noop, onConnected: noop }));
    expect(html.match(/<input[^>]*>/g)).toHaveLength(1);
  });

  it("names the server next to each account and leaves GitHub accounts out", () => {
    const html = render(createElement(ForgejoAccountList, { accounts: [account(), account({ id: "g", provider: "github", display_name: "octo" })], onOpen: noop }));
    expect(html).toContain("on codeberg.org");
    expect(html).not.toContain("octo");
  });

  it("reports rights in Forgejo's words", () => {
    const access: AccountAccess = {
      token_kind: null,
      repositories: [{ full_name: "ada/shop", private: true }],
      more: false,
      tried_on: "ada/shop",
      rights: [
        { right: "contents", state: "granted" },
        { right: "issues", state: "missing" },
      ],
      checked_at: "2026-12-22T10:00:00Z",
    };
    const html = render(createElement(AccessReport, { access, provider: "forgejo" }));
    expect(html).toContain("Missing: give Issue “Read and write”");
    expect(html).not.toContain("GitHub");
  });

  it("shows what Forgejo does not get yet as switched-off controls with their reasons", () => {
    const html = render(createElement(ForgejoPanel));
    expect(html.match(/aria-disabled="true"/g)).toHaveLength(NOT_FOR_FORGEJO.length);
    expect(html).toContain("Not available for Forgejo yet");
    expect(html).toContain("these read GitHub");
  });

  it("offers fix tasks when tests fail, in Forgejo's words", () => {
    const panel = render(createElement(ForgejoPanel));
    expect(panel).toContain("Fix tasks when tests fail");
    expect(NOT_FOR_FORGEJO).not.toContain("testFixes");
    const form = (forgejo: boolean) =>
      render(createElement(CiWatchForm, { api: {} as RepositoriesApi, repositoryId: "r1", forgejo, saved: { enabled: true, max_fix_attempts: 3 }, onSaved: noop }));
    expect(form(true)).toContain("Forgejo is only read");
    expect(form(true)).not.toContain("GitHub");
    expect(form(false)).toContain("GitHub is only read");
  });

  it("offers tasks from review comments, asking for Forgejo user names", () => {
    expect(render(createElement(ForgejoPanel))).toContain("Tasks from review comments");
    const form = (forgejo: boolean, reviewers: string[]) =>
      render(createElement(PrCommentsForm, { repositoryId: "r1", forgejo, saved: { enabled: true, max_fix_tasks: 3, reviewers }, onSaved: noop }));
    const html = form(true, ["ann.lee"]);
    expect(html).toContain("Forgejo user names");
    expect(html).not.toContain("GitHub");
    expect(html).not.toContain("is not a Forgejo user name");
    expect(badLogin(["ann.lee"])).toBeNull();
    expect(form(false, ["ann"])).toContain("GitHub user names");
  });
});
