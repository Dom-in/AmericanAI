/** Static rendering tests: the choice for finished work, and prepared pull requests with their button. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ConnectForm } from "./ConnectRepoDialog";
import { FinishChoicePanel, FinishLine, FinishNotice } from "./FinishChoice";
import { REPO_ID, pendingApi } from "./fixtures.test-data";
import { PullRequestsBody } from "./PullRequests";
import { openErrorText, problemText } from "./pullRequestText";
import type { FinishChoice, GitAccount, PreparedPullRequest } from "./types";

const noop = () => {};
const choice = (over: Partial<FinishChoice> = {}): FinishChoice => ({
  repository_id: REPO_ID,
  repository: "example/game-server",
  opens_itself: false,
  chosen: false,
  chosen_at: null,
  selected: true,
  has_account: true,
  work_branch: "dev",
  ...over,
});
const pr = (over: Partial<PreparedPullRequest> = {}): PreparedPullRequest => ({
  id: "p1",
  repository_id: REPO_ID,
  repository: "example/game-server",
  branch: "ai/ada/fix-login",
  task_id: "t1",
  employee_id: "e1",
  employee: "Ada",
  base_branch: "dev",
  head_commit: "a".repeat(40),
  title: "Fix the login",
  body: "What changed",
  files: [{ path: "src/login.rs", added: 3, deleted: 1 }],
  state: "ready",
  problem: null,
  pr_number: null,
  pr_url: null,
  created_at: "2026-12-20T10:00:00Z",
  updated_at: "2026-12-20T10:00:00Z",
  tracked: false,
  merged: false,
  closed: false,
  ...over,
});
const ACCOUNT: GitAccount = { id: "a1", provider: "github", display_name: "example", auth_kind: "personal_access_token", base_url: null, login: "example", has_token: true, enabled: true, created_at: "2026-12-20T10:00:00Z", updated_at: "2026-12-20T10:00:00Z" };
const cards = (...all: PreparedPullRequest[]) => renderToStaticMarkup(createElement(PullRequestsBody, { api: pendingApi, all, onSettled: noop }));

describe("the choice for finished work", () => {
  it("offers two answers in the settings, never merging, and starts on the saved one", () => {
    const html = renderToStaticMarkup(createElement(FinishChoicePanel, { api: pendingApi, choice: choice(), onChanged: noop }));
    expect(html.match(/type="radio"/g)).toHaveLength(2);
    expect(html).toMatch(/is-picked"><input[^>]*checked=""[^>]*><span class="cell-stack"><span>Prepare it and let me open it/);
    expect(html).toContain("opens a pull request into dev. It never merges.");
    expect(html).toContain("also covers employees and companies set to ask you before every change");
  });

  it("is asked when connecting, with preparing picked", () => {
    const html = renderToStaticMarkup(createElement(ConnectForm, { api: pendingApi, accounts: [ACCOUNT], onConnected: noop, onClose: noop }));
    expect(html).toMatch(/is-picked"><input[^>]*checked=""[^>]*><span class="cell-stack"><span>Prepare it and let me open it/);
    expect(html).toContain("Open a pull request by itself");
  });

  it("says in one line which answer is on, only where employees may work", () => {
    const line = (c: FinishChoice) => renderToStaticMarkup(createElement(FinishLine, { choice: c }));
    expect(line(choice())).toContain("Prepares pull requests, you open them");
    expect(line(choice({ opens_itself: true }))).toContain("Opens pull requests by itself");
    expect(line(choice({ has_account: false }))).toContain("No GitHub account");
    expect(line(choice({ selected: false }))).toBe("");
  });

  it("shows the notice until the owner has answered", () => {
    const notice = (c: FinishChoice) => renderToStaticMarkup(createElement(FinishNotice, { api: pendingApi, choices: [c], onChanged: noop }));
    expect(notice(choice())).toContain("How should finished work come back to you?");
    expect(notice(choice({ chosen: true }))).toBe("");
    expect(notice(choice({ selected: false }))).toBe("");
  });
});

describe("prepared pull requests", () => {
  it("show title, text, files, target and the button", () => {
    const html = cards(pr());
    for (const text of ["Fix the login", "What changed", "src/login.rs", "1 changed file", "example/game-server, into dev", "Ada", "Open pull request"]) expect(html).toContain(text);
  });

  it("offer an update when new work waits for an open one, and a new one when it was closed", () => {
    const known = { pr_number: 7, pr_url: "https://github.com/example/game-server/pull/7", tracked: true };
    expect(cards(pr(known))).toContain("Update pull request");
    const closed = cards(pr({ ...known, closed: true, problem: "pull request #7 was closed on the host" }));
    expect(closed).toContain("Open pull request");
    expect(closed).toContain("Someone closed the pull request on GitHub");
  });

  it("have no button when the rules refused them, and leave opened ones to the merge card", () => {
    const blocked = cards(pr({ state: "blocked", problem: "a secret in config.txt" }));
    expect(blocked).not.toContain("<button type=\"button\" class=\"btn");
    expect(blocked).toContain("a secret in config.txt");
    expect(cards(pr({ state: "open", pr_number: 7, tracked: true }))).toBe("");
    expect(cards(pr({ state: "open", pr_number: 7, tracked: false }))).toContain("Open on GitHub");
  });

  it("never links to anything but https", () => {
    expect(cards(pr({ state: "open", pr_number: 7, pr_url: "javascript:alert(1)" }))).not.toContain("<a ");
  });

  it("explain a known problem in plain words and keep an unknown one", () => {
    expect(problemText({ problem: null })).toBeNull();
    expect(problemText({ problem: "forbidden: the emergency stop is on" })).toContain("emergency stop was on");
    expect(problemText({ problem: "forbidden: it holds what looks like a secret (github token); nothing was published" })).toContain("password or key");
    expect(problemText({ problem: "HTTP 422" })).toBe("Why it was not opened: HTTP 422");
  });

  it("say that newer work came in, when the click was for older work", () => {
    expect(openErrorText(new Error("conflict: there is newer work than the one you looked at; look at the changes and open it again"))).toContain("New work came in");
    expect(openErrorText(new Error("HTTP 422"))).toBe("HTTP 422");
  });
});
