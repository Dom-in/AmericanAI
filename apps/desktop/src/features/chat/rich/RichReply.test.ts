import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { beforeAll, describe, expect, it } from "vitest";
import { LINES_SHOWN } from "./CodeCard";
import { preloadRichReply, RichReply } from "./RichReply";
import { MAX_BLOCK_CHARS } from "./split";
import { ROWS_SHOWN } from "./TableCard";

const html = (text: string, streaming = false) => renderToString(createElement(RichReply, { text, streaming })).replaceAll("<!-- -->", "");
const count = (text: string, part: string) => text.split(part).length - 1;

describe("before the parser is loaded", () => {
  it("shows the text as plain blocks", () => {
    const out = html("# Title\n\nSome **bold** text");
    expect(out).toContain("# Title");
    expect(out).not.toContain("<h3");
  });
});

describe("RichReply", () => {
  // The first load transforms react-markdown and GFM, which can take long on a busy machine.
  beforeAll(async () => void (await preloadRichReply()), 120_000);

  it("puts headings below the page's own in the outline", () => {
    expect(html("# One\n\n## Two")).toMatch(/<h3 class="rr-h1">One<\/h3>.*<h4 class="rr-h2">Two<\/h4>/);
  });

  it("shows a table as a card, with column names on the cells and both copy actions", () => {
    const out = html("| Channel | Copy | Visual |\n|---|:-:|---|\n| Blog | ✓ | ✗ |");
    expect(out).toContain('data-columns="many"');
    expect(out).toContain('data-label="Channel"');
    expect(out).toContain('<span class="rr-yes">✓</span>');
    expect(out).toContain('<span class="rr-no">✗</span>');
    expect(out).toContain("1 row");
    expect(out).toContain("Copy as CSV");
  });

  it("folds a long table and long code, and says how long they are", () => {
    const table = html(`| N |\n|---|\n${Array.from({ length: 120 }, (_, i) => `| ${i} |`).join("\n")}`);
    expect(count(table, "<td")).toBe(ROWS_SHOWN);
    expect(table).toContain("120 rows");
    const code = html(`\`\`\`py\n${Array.from({ length: 40 }, (_, i) => `line${i}.`).join("\n")}\n\`\`\``);
    expect(code).toContain("40 lines");
    expect(code).toContain(">py<");
    expect(code).toContain(`line${LINES_SHOWN - 1}.`);
    expect(code).not.toContain(`line${LINES_SHOWN}.`);
  });

  it("shows checklists as marks, not as controls", () => {
    const out = html("- [x] done\n- [ ] open");
    expect(out).not.toContain("<input");
    expect(count(out, "rr-task-done")).toBe(1);
    expect(out).toContain("Not done:");
  });

  it("shows a diagram with its controls, and only its code while it is still arriving", () => {
    const done = html("```mermaid\nflowchart LR\nA-->B\n```", true);
    expect(done).toContain("Preview");
    expect(done).toContain("Drawing the diagram");
    const open = html("```mermaid\nflowchart LR\nA--", true);
    expect(open).toContain("A--");
    expect(open).not.toContain("Preview");
    // A reply that was stopped halfway is tried anyway.
    expect(html("```mermaid\nflowchart LR\nA-->B")).toContain("Preview");
  });

  it("previews a finished page or SVG picture, and shows only the code while it is still arriving", () => {
    for (const [lang, name] of [["html", "HTML"], ["svg", "SVG"]]) {
      const done = html(`\`\`\`${lang}\n<p>hi</p>\n\`\`\``);
      expect(done).toContain(`data-preview="${lang}"`);
      expect(done).toContain(`>${name}<`);
      expect(done).toContain('aria-pressed="true">Preview');
      expect(done).toContain("Expand");
      expect(done).toContain("Buttons, links and forms in it do nothing");
      const open = html(`\`\`\`${lang}\n<p>hi`, true);
      expect(open).toContain("&lt;p&gt;hi");
      expect(open).not.toMatch(/aria-pressed|Expand|do nothing/);
    }
    expect(html("```xml\n<a/>\n```")).not.toContain("data-preview");
  });

  it("does not put the frame of a preview in the page before it is near the screen", () => {
    expect(html("```html\n<p>hi</p>\n```")).not.toContain("<iframe");
  });

  it("looks the same when it is streamed, apart from the fade", () => {
    const text = "## A\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nEnd.\n";
    expect(html(text, true).replaceAll(" rr-in", "")).toBe(html(text));
  });
});

describe("hostile replies", () => {
  beforeAll(async () => void (await preloadRichReply()), 120_000);

  it("never turns HTML into elements", () => {
    const out = html('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n<iframe src="https://evil.test"></iframe>\n\n| a |\n|---|\n| <svg onload=alert(1)> |');
    expect(out).not.toMatch(/<(script|img|iframe|svg onload)/i);
    expect(out).toContain("&lt;script&gt;");
  });

  it.each(["javascript:alert(1)", "JaVaScRiPt:alert(1)", "java&#10;script:alert(1)", "data:text/html,<script>alert(1)</script>", "vbscript:x", "file:///C:/Windows"])(
    "makes a link to %s plain text",
    (href) => {
      const out = html(`[click](<${href}>)`);
      expect(out).toContain("click");
      expect(out).not.toMatch(/<(a|button)\b|href=/);
    },
  );

  it("has no real links or images, so nothing is fetched or opened", () => {
    const out = html("[ok](https://example.com) ![pic](https://example.com/p.png)\n\n[r][1]\n\n[1]: https://example.com/r");
    expect(out).not.toMatch(/<a\b|<img\b|href=|src=/);
    expect(count(out, "rr-link")).toBe(2);
  });

  it("shows a huge block as folded plain text instead of parsing it", () => {
    const out = html("*".repeat(MAX_BLOCK_CHARS + 1));
    expect(out).toContain("plain text");
    expect(out).not.toContain("<em");
  });

  it("copes with broken syntax", () => {
    for (const text of ["```js\nnever closed", "| a | b\n|--", "[x](", "**", "> > > -\n\t\t```", "\u0000\uFFFD", ""]) expect(() => html(text)).not.toThrow();
  });
});
