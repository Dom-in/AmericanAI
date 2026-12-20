/** Draft cards: what counts as a change, the arguments shown, the command's shape and static rendering. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { draftCardsApi } from "@/lib/api-draft-cards";
import { DraftText, EditedText } from "./DraftText";
import { changedTexts, hasBlank, labelKey, withTexts } from "./logic";
import type { DraftState } from "./useDraftCard";

const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'");
const fields = [
  { name: "title", text: "Fix" },
  { name: "body", text: "one\r\ntwo" },
];

const state = (extra: Partial<DraftState> = {}): DraftState => ({
  fields: [{ name: "body", text: "Teh fix\nThanks" }],
  error: null,
  digest: "d",
  editing: false,
  texts: {},
  changed: {},
  isChanged: false,
  isBlank: false,
  edit: () => {},
  setText: () => {},
  reset: () => {},
  ...extra,
});

describe("what counts as a change", () => {
  it("ignores untouched boxes and line-ending differences, and names no unknown field", () => {
    expect(changedTexts(fields, {})).toEqual({});
    expect(changedTexts(fields, { title: "Fix", body: "one\ntwo" })).toEqual({});
    expect(changedTexts(fields, { body: "one\nthree", to: "someone else" })).toEqual({ body: "one\nthree" });
  });

  it("a blank changed text cannot be sent", () => {
    expect(hasBlank({ body: " \n" })).toBe(true);
    expect(hasBlank({ body: "x" })).toBe(false);
    expect(hasBlank({})).toBe(false);
  });

  it("the arguments shown are the ones that would run", () => {
    const args = { to: "issue 7", body: "teh" };
    expect(withTexts(args, {})).toBe(args);
    expect(withTexts(args, { body: "the" })).toEqual({ to: "issue 7", body: "the" });
    expect(withTexts(null, { body: "the" })).toBeNull();
  });

  it("labels known argument names and leaves others alone", () => {
    expect([labelKey("subject"), labelKey("summary"), labelKey("message"), labelKey("blurb")]).toEqual(["title", "description", "text", null]);
  });
});

describe("the command", () => {
  beforeEach(() => invoke.mockReset());
  it("sends the digest that was shown, the changed texts and the inbox fingerprint", async () => {
    invoke.mockResolvedValue({});
    const approval = { digest: "d", texts: { body: "the" }, fingerprint: "f", note: null };
    await draftCardsApi.approve("a1", approval);
    expect(invoke.mock.calls[0]?.slice(0, 2)).toEqual(["draft_card_approve", { id: "a1", approval }]);
  });
});

describe("the card", () => {
  const render = (draft: DraftState, tool = "message.send") => renderToStaticMarkup(createElement(DraftText, { draft, tool }));

  it("shows nothing for a call without outgoing text", () => {
    expect(render(state({ fields: [] }))).toBe("");
  });

  it("shows the text with one button to edit it", () => {
    const html = render(state());
    expect(textOf(html)).toContain("Teh fix");
    expect(textOf(html)).toContain("Edit text");
    expect(html).not.toContain("<textarea");
  });

  it("shows before and after once something changed", () => {
    const changed = { body: "The fix\nThanks" };
    const html = render(state({ editing: true, texts: changed, changed, isChanged: true }));
    expect(html).toContain("<textarea");
    expect(html).toMatch(/is-removed.*Teh fix/s);
    expect(html).toMatch(/is-added.*The fix/s);
    expect(textOf(html)).toContain("Allowing sends exactly your text");
  });

  it("says why a blank text cannot be sent", () => {
    const changed = { body: " " };
    expect(textOf(render(state({ editing: true, texts: changed, changed, isChanged: true, isBlank: true })))).toContain("cannot be empty");
  });

  it("says where pull request text goes", () => {
    expect(textOf(render(state(), "git.open_pull_request"))).toContain("The title comes from the task");
  });

  it("a decided request keeps both texts", () => {
    const edit = { approval_id: "a1", edited_at: "2026-12-20T10:00:00Z", changes: [{ name: "body", before: "teh", after: "the" }] };
    const text = textOf(renderToStaticMarkup(createElement(EditedText, { edit })));
    expect(text).toContain("Text changed before it was sent");
    expect(text).toMatch(/Before: teh.*After: the/);
  });
});
