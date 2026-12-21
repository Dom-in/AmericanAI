import { describe, expect, it } from "vitest";
import { isInlinePicture, keepsAttribute, prepareCss, prepareInlineCss, previewHead, previewKind, previewKindOfFile, PREVIEW_POLICY, REMOVED_ELEMENTS } from "./previewRules";

// What the browser does with these pages is checked in a real one: tools/check-previews.mjs.

describe("which blocks are previewed", () => {
  it.each([["html", "html"], ["HTML", "html"], ["htm", "html"], ["xhtml", "html"], ["svg", "svg"], ["xml", null], ["jsx", null], ["vue-html", null], [null, null]])("%s is %s", (language, kind) => {
    expect(previewKind(language)).toBe(kind);
  });
});

describe("which files are previewed", () => {
  it.each([["index.html", "html"], ["a.b.HTM", "html"], ["logo.svg", "svg"], ["html", null], ["page.html.txt", null], ["main.ts", null]])("%s is %s", (name, kind) => {
    expect(previewKindOfFile(name)).toBe(kind);
  });
});

describe("the frame's own policy", () => {
  it("allows inline styles and pictures in the text, and no address at all", () => {
    expect(PREVIEW_POLICY).toMatch(/^default-src 'none';/);
    expect(PREVIEW_POLICY).not.toMatch(/script-src|https?:|'self'|\*|blob:|unsafe-eval/);
  });

  it("comes before everything it has to hold for", () => {
    expect(previewHead("html").startsWith('<meta http-equiv="Content-Security-Policy"')).toBe(true);
  });
});

describe("what a page may keep", () => {
  it("drops elements that run, load or embed", () => {
    const names = REMOVED_ELEMENTS.split(", ");
    for (const name of ["script", "iframe", "object", "embed", "base", "link", "meta", "template", "video", "animate", "set"]) expect(names).toContain(name);
  });

  it.each([
    ["div", "onclick", "x()"], ["svg", "onload", "x()"], ["a", "href", "https://example.com"], ["a", "href", "javascript:x()"], ["a", "href", "#top"], ["a", "xlink:href", "#top"], ["area", "href", "/"],
    ["form", "action", "/"], ["button", "formaction", "/"], ["img", "srcset", "a.png 1x"], ["img", "src", "https://example.com/a.png"], ["img", "src", "a.png"], ["use", "href", "https://example.com/a.svg#x"],
    ["image", "href", "https://example.com/a.png"], ["input", "src", "data:image/png;base64,AAAA"], ["body", "background", "a.png"], ["input", "autofocus", ""], ["div", "SRCDOC", "x"], ["button", "popovertarget", "p"],
  ])("drops %s %s=%s", (tag, name, value) => {
    expect(keepsAttribute(tag, name, value)).toBe(false);
  });

  it.each([["div", "class", "a"], ["div", "style", "color:red"], ["use", "href", "#part"], ["textPath", "xlink:href", "#p"], ["img", "src", "data:image/png;base64,AAAA"], ["image", "href", "data:image/webp;base64,AAAA"], ["td", "colspan", "2"], ["div", "aria-label", "x"]])("keeps %s %s=%s", (tag, name, value) => {
    expect(keepsAttribute(tag, name, value)).toBe(true);
  });

  it("takes a picture written into the text, but no SVG that repeats or moves itself", () => {
    const svg = (body: string) => `data:image/svg+xml,${encodeURIComponent(`<svg>${body}</svg>`)}`;
    expect(isInlinePicture(svg("<path/>"))).toBe(true);
    expect(isInlinePicture(svg('<use href="#a"/>'))).toBe(false);
    expect(isInlinePicture(svg("<animateTransform/>"))).toBe(false);
    expect(isInlinePicture(`data:image/svg+xml;base64,${btoa("<svg><use/></svg>")}`)).toBe(false);
    expect(isInlinePicture("data:image/svg+xml,%E0%A4%A")).toBe(false);
    expect(isInlinePicture("data:text/html,<p>")).toBe(false);
    expect(isInlinePicture("https://example.com/data:image/png;x")).toBe(false);
  });
});

describe("styles", () => {
  it("counts pictures from outside and leaves those in the text", () => {
    const { css, blocked } = prepareCss(`a{background:url("https://x.test/a.png")}b{background:url(b.png)}c{fill:url(#g)}d{background:url('data:image/gif;base64,AAAA')}`);
    expect(blocked).toBe(2);
    expect(css).toBe(`a{background:none}b{background:none}c{fill:url(#g)}d{background:url('data:image/gif;base64,AAAA')}`);
  });

  it("gives heights of the window a fixed size", () => {
    expect(prepareCss("a{height:100vh;min-height:calc(50dvh - 10px);width:100vw}").css).toBe("a{height:380px;min-height:calc(190px - 10px);width:100vw}");
  });

  it("reads addresses with spaces, quotes and brackets, and leaves broken ones as they are", () => {
    expect(prepareCss(`a{background:URL(  'a b).png'  ) red}`)).toEqual({ css: "a{background:none red}", blocked: 1 });
    expect(prepareCss("a{background:url()}b{color:red}")).toEqual({ css: "a{background:none}b{color:red}", blocked: 0 });
    for (const broken of ["url(", 'url("x', "url( a b )", 'url("a" b)', "url(url(a", "url('"]) expect(prepareCss(broken)).toEqual({ css: broken, blocked: 0 });
    expect(prepareCss("a{width:url(a b);background:url(c.png)}").css).toBe("a{width:url(a b);background:none}");
  });

  // Searched in a lower-case copy, this was found again and again and never ended.
  it("keeps its place after letters that get longer in lower case", () => {
    const before = `/* ${"İ".repeat(40)} */`;
    expect(prepareCss(`${before}a{background:Url(https://x.test/a.png)}b{color:red}`)).toEqual({ css: `${before}a{background:none}b{color:red}`, blocked: 1 });
  });

  it("changes only whole heights", () => {
    expect(prepareCss("a{height:.5vh;--x100vh:1;top:12.5svh}.b100vh{}#a-100vh{}").css).toBe("a{height:1.9px;--x100vh:1;top:47.5px}.b100vh{}#a-100vh{}");
  });

  // This runs in the app's own window: while it takes long, nothing can be clicked, not even Stop.
  // Reading one of these from every place again took seconds. A linear read takes a few milliseconds.
  it.each([
    ["digits", "1".repeat(58_000)],
    ["digits and dots", "1.".repeat(29_000)],
    ["digits before a height", `${"1".repeat(58_000)}vh`],
    ["many heights", "1vh ".repeat(14_500)],
    ["an address of spaces", `url(${" ".repeat(58_000)}`],
    ["spaces after an address", `url(a${" ".repeat(58_000)}b`],
    ["addresses never closed", "url(".repeat(14_500)],
    ["addresses with spaces, never closed", "url( ".repeat(11_600)],
    ["quotes never closed", `url("${"url('".repeat(11_600)}`],
    ["quotes without an end bracket", 'url("a"'.repeat(8_000)],
    ["pictures in the text", "url(data:image/svg+xml,<<<<)".repeat(2_000)],
    ["one long picture", `url("data:image/svg+xml;${"base64 ;".repeat(3_500)},${"<a:".repeat(9_000)}")`],
    ["importance", `transition:${`!${" ".repeat(28)}`.repeat(2_000)}`],
    ["one long importance", `transition:!${" ".repeat(58_000)}`],
  ])("stays quick for %s", (_, css) => {
    const start = performance.now();
    prepareCss(css);
    prepareInlineCss(css);
    prepareInlineCss(`animation:${css}`);
    keepsAttribute("img", "src", css);
    expect(performance.now() - start).toBeLessThan(500);
  });

  it("lets a style on an element not insist on its animation", () => {
    expect(prepareInlineCss("animation:s 1s infinite !important").css).not.toContain("!important");
    expect(prepareInlineCss("color:red !important").css).toContain("!important");
  });
});
