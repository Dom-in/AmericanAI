import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Markdown, preloadMarkdown } from "./Markdown";

describe("Markdown (lazy)", () => {
  it("shows the text as plain blocks while the parser loads, then renders Markdown", async () => {
    const text = "# Title\n\nSome **bold** text";

    const before = renderToString(createElement(Markdown, { text }));
    expect(before).toContain("md-blocks");
    expect(before).toContain("# Title");
    expect(before).toContain("Some **bold** text");
    expect(before).not.toContain("<h1>");

    await preloadMarkdown();
    await Promise.resolve();

    const after = renderToString(createElement(Markdown, { text }));
    expect(after).toContain("<h1>Title</h1>");
    expect(after).toContain("<strong>bold</strong>");
    // The first load transforms react-markdown + GFM, which can take several seconds on a busy machine.
  }, 120_000);

  it("returns the same pending load on every call", () => {
    expect(preloadMarkdown()).toBe(preloadMarkdown());
  });
});
