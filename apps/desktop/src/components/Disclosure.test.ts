import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Disclosure } from "./Disclosure";

const html = (defaultOpen?: boolean) => renderToStaticMarkup(createElement(Disclosure, { title: "Pauses", summary: "Stop new work", defaultOpen, children: "the content" }));

describe("Disclosure", () => {
  it("closed: says what it is for, loads nothing, and tells assistive technology it is closed", () => {
    const out = html();
    expect(out).toContain("Stop new work");
    expect(out).toContain('aria-expanded="false"');
    expect(out).not.toContain("the content");
  });
  it("open: shows its content and names the region it controls", () => {
    const out = html(true);
    expect(out).toContain('aria-expanded="true"');
    expect(out).toContain("the content");
    const controls = /aria-controls="([^"]+)"/.exec(out)?.[1];
    expect(out).toContain(`id="${controls}"`);
  });
});
