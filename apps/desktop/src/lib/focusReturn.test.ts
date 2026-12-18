/**
 * Focus return for Dialog and the command palette. vitest runs without a DOM library,
 * so the focus logic is tested against a small fake document, and the components are
 * checked statically (rendered markup and source) for using it.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import paletteSource from "@/app/CommandPalette.tsx?raw";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import dialogSource from "@/components/Dialog.tsx?raw";
import { captureFocus, type FocusDocument } from "./focusReturn";

class FakeElement {
  attrs = new Map<string, string>();
  constructor(
    private doc: FakeDocument,
    public name: string,
    public isConnected = true,
    private focusable = true,
  ) {}
  focus() {
    if (this.isConnected && (this.focusable || this.attrs.has("tabindex"))) this.doc.activeElement = this;
  }
  hasAttribute(n: string) {
    return this.attrs.has(n);
  }
  setAttribute(n: string, v: string) {
    this.attrs.set(n, v);
  }
  removeAttribute(n: string) {
    this.attrs.delete(n);
  }
  onBlur: (() => void) | null = null;
  addEventListener(_type: "blur", listener: () => void) {
    this.onBlur = listener;
  }
}

class FakeDocument implements FocusDocument {
  body: FakeElement;
  activeElement: unknown;
  elements = new Map<string, FakeElement>();
  constructor() {
    this.body = new FakeElement(this, "body");
    this.activeElement = this.body;
  }
  querySelector(selector: string) {
    return this.elements.get(selector) ?? null;
  }
}

describe("captureFocus", () => {
  it("returns focus to the element that opened the dialog", () => {
    const doc = new FakeDocument();
    const opener = new FakeElement(doc, "Rename button");
    opener.focus();
    const restore = captureFocus(doc);
    // The dialog takes focus, then unmounts: the browser leaves focus on <body>.
    new FakeElement(doc, "dialog input").focus();
    doc.activeElement = doc.body;
    restore();
    expect(doc.activeElement).toBe(opener);
  });

  it("falls back to the page heading when the opener was removed, making it focusable", () => {
    const doc = new FakeDocument();
    const opener = new FakeElement(doc, "Delete row button");
    const heading = new FakeElement(doc, "h1", true, false);
    doc.elements.set("#main h1", heading);
    opener.focus();
    const restore = captureFocus(doc);
    opener.isConnected = false;
    doc.activeElement = doc.body;
    restore();
    expect(doc.activeElement).toBe(heading);
    expect(heading.attrs.get("tabindex")).toBe("-1");
    // The tabindex is temporary: it goes when focus leaves.
    heading.onBlur?.();
    expect(heading.hasAttribute("tabindex")).toBe(false);
  });

  it("falls back to the main region when there is no heading", () => {
    const doc = new FakeDocument();
    const main = new FakeElement(doc, "main", true, false);
    main.setAttribute("tabindex", "-1");
    doc.elements.set("#main", main);
    const restore = captureFocus(doc); // opened with focus on <body>
    restore();
    expect(doc.activeElement).toBe(main);
  });

  it("does nothing harmful when neither opener nor fallback exists", () => {
    const doc = new FakeDocument();
    const restore = captureFocus(doc);
    expect(() => restore()).not.toThrow();
    expect(doc.activeElement).toBe(doc.body);
  });
});

describe("Dialog", () => {
  it("captures the opener when it opens and restores it in the cleanup that runs on close or unmount", () => {
    expect(dialogSource).toMatch(/useLayoutEffect\(\(\) => \{[\s\S]*const restoreFocus = captureFocus\(\);[\s\S]*showModal\(\);[\s\S]*return \(\) => \{[\s\S]*restoreFocus\(\);[\s\S]*\}, \[open\]\);/);
  });

  it("does the same in the command palette", () => {
    expect(paletteSource).toMatch(/useLayoutEffect\(\(\) => \{[\s\S]*const restoreFocus = captureFocus\(\);[\s\S]*showModal\(\);[\s\S]*return \(\) => \{[\s\S]*restoreFocus\(\);[\s\S]*\}, \[open\]\);/);
  });

  it("is named by its visible title, described by its description, and carries its own live region", () => {
    const html = renderToStaticMarkup(createElement(Dialog, { open: true, onClose: () => {}, title: "Rename conversation", description: "Shown in the list.", children: "body" }));
    const labelledBy = /aria-labelledby="([^"]+)"/.exec(html)?.[1];
    const describedBy = /aria-describedby="([^"]+)"/.exec(html)?.[1];
    expect(labelledBy).toBeTruthy();
    expect(html).toContain(`<h2 class="dialog-title" id="${labelledBy}">Rename conversation</h2>`);
    expect(html).toContain(`id="${describedBy}">Shown in the list.</p>`);
    expect(html).not.toContain("aria-label=\"Rename conversation\"");
    expect(html).toContain('aria-live="polite"');
  });

  it("renders nothing while closed", () => {
    expect(renderToStaticMarkup(createElement(Dialog, { open: false, onClose: () => {}, title: "x", children: "body" }))).toBe("");
  });

  it("starts a confirmation on Cancel, not on the destructive action", () => {
    const html = renderToStaticMarkup(createElement(ConfirmDialog, { open: true, onClose: () => {}, onConfirm: () => {}, title: "Delete?", confirmLabel: "Delete", danger: true, children: "Sure?" }));
    expect(html).toMatch(/<button[^>]*data-autofocus="true"[^>]*><span>Cancel<\/span>/);
  });
});
