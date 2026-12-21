/** A task's result: practice mode's line in the owner's language, and the run report as a link. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { shownBody } from "@/features/chat/people";
import { setLocale } from "@/lib/i18n";
import { Deliverable } from "./TaskPage";

afterEach(() => setLocale("en"));

const html = (item: { name: string; kind: string; location: string }) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(Deliverable, { item })));

describe("a task's result", () => {
  it("says practice mode's line in the owner's language", async () => {
    await setLocale("pl");
    expect(shownBody("[mock:mock-fast] Practice mode: this is not a real AI.", false)).toMatch(/^Tryb próbny/);
  });

  it("opens the run report by a plain name, never by its id", async () => {
    await setLocale("pl");
    const out = html({ name: "Run report", kind: "run_report", location: "run:r1" });
    expect(out).toContain('href="/agents/r1"');
    expect(out).toContain("Raport z pracy");
    expect(out).not.toContain("run:r1");
  });

  it("shows any other deliverable as it is", () => {
    expect(html({ name: "Draft", kind: "file", location: "out/draft.md" })).toContain("out/draft.md");
  });
});
