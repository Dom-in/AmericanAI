import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { PrCommentSettings, PrCommentStatus } from "@/lib/api-pr-comments";
import { badLogin, draftOf, isDirty, parseLogins, prState, settingsOf, validMax } from "./logic";
import { PrCommentsForm, PrCommentsList } from "./PrCommentsPanel";

const saved: PrCommentSettings = { enabled: true, max_fix_tasks: 3, reviewers: ["ann", "dependabot[bot]"] };
const pr = (over: Partial<PrCommentStatus> = {}): PrCommentStatus => ({
  repository_id: "r",
  pr_number: 7,
  employee_id: "e",
  last_task: null,
  fix_tasks: 0,
  left_to_owner: 0,
  owner_notified_at: null,
  last_checked_at: "2026-12-20T10:00:00Z",
  next_check_at: null,
  last_error: null,
  ...over,
});

describe("logins", () => {
  it("accepts commas, spaces and @, and drops repeats", () => {
    expect(parseLogins(" @ann, Ann\nbob;dependabot[bot] ")).toEqual(["ann", "bob", "dependabot[bot]"]);
    expect(parseLogins("  ")).toEqual([]);
  });
  it("finds what cannot be a login", () => {
    expect(badLogin(["ann", "a/b"])).toBe("a/b");
    expect(badLogin(["ann", "name_company", "x[bot]"])).toBeNull();
  });
});

describe("draft", () => {
  it("is only dirty when the saved value would change", () => {
    const d = draftOf(saved);
    expect(isDirty(d, saved)).toBe(false);
    expect(isDirty({ ...d, reviewers: "@ann  dependabot[bot]" }, saved)).toBe(false);
    expect(isDirty({ ...d, reviewers: "ann" }, saved)).toBe(true);
    expect(settingsOf({ ...d, max: 5 }).max_fix_tasks).toBe(5);
  });
  it("limits the number of tasks", () => {
    expect([0, 1, 10, 11, 2.5, NaN].map(validMax)).toEqual([false, true, true, false, false, false]);
  });
});

describe("prState", () => {
  it("puts what needs the owner first", () => {
    expect(prState(pr({ owner_notified_at: "2026-12-20T10:00:00Z", last_error: "x" }))).toBe("needsYou");
    expect(prState(pr({ last_error: "x", last_task: "t", fix_tasks: 1 }))).toBe("error");
    expect(prState(pr({ last_checked_at: null }))).toBe("notChecked");
    expect(prState(pr({ last_task: "t", fix_tasks: 1 }))).toBe("hasTask");
    expect(prState(pr({ last_task: "t", fix_tasks: 0 }))).toBe("quiet");
  });
});

describe("rendering", () => {
  const form = (s: PrCommentSettings) => renderToStaticMarkup(createElement(PrCommentsForm, { repositoryId: "r", saved: s, onSaved: () => {} }));
  it("shows the logins and the limit only when it is on", () => {
    expect(form({ enabled: false, max_fix_tasks: 3, reviewers: [] })).not.toContain("<input");
    const on = form(saved);
    expect(on).toContain("ann, dependabot[bot]");
    expect(on).toContain('type="number"');
  });
  it("links the task and shows an error as text", () => {
    const list = (items: PrCommentStatus[]) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(PrCommentsList, { items, employees: new Map([["e", "Ada"]]) })));
    const html = list([pr({ last_task: "task-1", fix_tasks: 1 }), pr({ pr_number: 8, last_error: "<b>bad</b>" })]);
    expect(html).toContain('href="/tasks/task-1"');
    expect(html).toContain("Ada");
    expect(html).toContain("&lt;b&gt;bad&lt;/b&gt;");
    expect(list([])).toContain("No open pull request");
  });
});
