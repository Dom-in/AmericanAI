/** Discord updates: what the form asks for, what it sends, and what a channel shows. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { messagesOf } from "@/lib/i18n";
import { formOf, HELD_BY, ITEM_STATES, nextProblem, REPOSITORY_EVENTS, SKIP_REASONS, toggleEvent, toggleRepository, toInput, WORK_EVENTS, type UpdateForm, type UpdatePost } from "./model";
import { UpdatePostPanelView } from "./UpdatesAppDetail";

// Made up for the test: not a real webhook.
const ADDRESS = `https://discord.com/api/webhooks/${"1".repeat(18)}/${"a".repeat(68)}`;
const open = () => false;

function post(over: Partial<UpdatePost> = {}): UpdatePost {
  return {
    id: "p1",
    name: "Shop news",
    enabled: true,
    events: ["pr_merged", "release"],
    company_id: null,
    repositories: [{ repository_id: "r1", full_name: "northwind/shop", is_private: false, private_ok: false, last_checked_at: null, rate_limited_until: null, last_error: null }],
    held_by: null,
    blocked_until: null,
    waiting: 0,
    last_posted_at: null,
    last_error: null,
    recent: [],
    ...over,
  };
}

const html = (p: UpdatePost, company: string | null = null) => {
  const none = () => undefined;
  return renderToStaticMarkup(createElement(UpdatePostPanelView, { post: p, company, busy: false, testing: false, onToggle: none, onTest: none, onEdit: none, onRemove: none }));
};

describe("the form", () => {
  const filled: UpdateForm = { ...formOf(null, "News"), address: ADDRESS, repositories: { r1: false } };

  it("asks for one thing at a time", () => {
    expect(nextProblem(formOf(null, "News"), false, open)).toBe("needAddress");
    expect(nextProblem({ ...filled, repositories: {} }, false, open)).toBe("needRepository");
    expect(nextProblem({ ...filled, events: [] }, false, open)).toBe("needEvent");
    expect(nextProblem({ ...filled, name: " " }, false, open)).toBe("needName");
    expect(nextProblem(filled, false, open)).toBeNull();
  });

  it("takes only Discord's webhook addresses", () => {
    for (const address of ["https://example.com/api/webhooks/1/a", ADDRESS.replace("https:", "http:"), ADDRESS.replace("discord.com", "discord.com.example.com"), ADDRESS.replace("discord.com", "discord.com@example.com"), `${ADDRESS}?wait=true`]) {
      expect(nextProblem({ ...filled, address }, false, open), address).toBe("badAddress");
    }
  });

  it("wants a separate yes for a private repository, and waits for GitHub's answer", () => {
    expect(nextProblem(filled, false, () => undefined)).toBe("askingGitHub");
    expect(nextProblem(filled, false, () => true)).toBe("needPrivate");
    expect(nextProblem({ ...filled, repositories: { r1: true } }, false, () => true)).toBeNull();
    // Choosing it again asks again.
    const again = toggleRepository(toggleRepository({ ...filled, repositories: { r1: true } }, "r1", false), "r1", true);
    expect(again.repositories).toEqual({ r1: false });
  });

  it("needs a company only for work in the app", () => {
    const work = toggleEvent({ ...filled, repositories: {}, events: [] }, "task_finished", true);
    expect(nextProblem(work, false, open)).toBe("needCompany");
    expect(nextProblem({ ...work, company: "c1" }, false, open)).toBeNull();
    expect(toInput({ ...filled, company: "c1" }).company_id).toBeNull();
    expect(toInput({ ...work, company: "c1" }).company_id).toBe("c1");
  });

  it("keeps the stored address when editing and never has it", () => {
    const form = formOf(post(), "x");
    expect(form.address).toBe("");
    expect(nextProblem(form, true, open)).toBeNull();
    expect(toInput(form)).toEqual({ name: "Shop news", address: null, repositories: [{ repository_id: "r1", private_ok: false }], events: ["pr_merged", "release"], company_id: null });
  });
});

describe("a channel", () => {
  it("says why posts are held", () => {
    expect(html(post())).toContain("Nothing posted yet");
    expect(html(post({ held_by: "refused" }))).toContain("Discord refused the address");
    expect(html(post({ held_by: "emergency_stop", waiting: 2 }))).toContain("2 updates waiting");
    expect(html(post({ enabled: false, held_by: "quiet_hours" }))).toContain("Nothing is posted until you switch it on");
  });

  it("says when a repository became private", () => {
    const p = post();
    expect(html({ ...p, repositories: [{ ...p.repositories[0]!, is_private: true }] })).toContain("now private, so nothing is posted");
  });

  it("shows names from GitHub as plain text", () => {
    const out = html(post({ recent: [{ event: "pr_merged", label: "<img src=x>", at: new Date().toISOString(), state: "skipped", reason: "too_old" }] }));
    expect(out).not.toContain("<img");
    expect(out).toContain("not posted: too old");
  });
});

it("has a text for every value the backend sends", () => {
  const en = messagesOf("en");
  const keys = [...[...REPOSITORY_EVENTS, ...WORK_EVENTS].map((e) => `event.${e}`), ...ITEM_STATES.map((s) => `state.${s}`), ...SKIP_REASONS.map((r) => `reason.${r}`), ...HELD_BY.map((h) => `held.${h}`)];
  expect(keys.filter((k) => !en.has(`updatePosts.${k}`))).toEqual([]);
});
