import { keepsAttribute, MAX_PREVIEW_CHARS, MAX_PREVIEW_DEPTH, MAX_PREVIEW_ELEMENTS, prepareCss, prepareInlineCss, PreviewError, previewHead, REMOVED_ELEMENTS, type PreviewKind } from "./previewRules";

export interface Preview {
  /** The whole document for the frame's `srcdoc`. Never put it anywhere else. */
  html: string;
  /** Its words, for people who cannot see the frame. */
  text: string;
  /** Pictures from outside that are not shown. */
  blocked: number;
  /** It had JavaScript, which did not run. */
  hadScript: boolean;
}

/** Words read to a screen reader; the rest is under Code. */
const TEXT_CHARS = 600;

function tooDeep(root: Element): boolean {
  const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
  let count = 0;
  let depth = 0;
  for (let node: Node | null = root; node; ) {
    if (++count > MAX_PREVIEW_ELEMENTS || depth > MAX_PREVIEW_DEPTH) return true;
    if (walker.firstChild()) depth += 1;
    else {
      while (!walker.nextSibling()) {
        if (!walker.parentNode()) return false;
        depth -= 1;
      }
    }
    node = walker.currentNode;
  }
  return false;
}

/** Parts that repeat parts that repeat parts: a short text can ask for millions of shapes. */
function repeatsRepeats(doc: Document): boolean {
  const uses = [...doc.querySelectorAll("use")];
  return uses.length > 200 || uses.some((use) => {
    const id = (use.getAttribute("href") ?? use.getAttribute("xlink:href") ?? "").trim().slice(1);
    const target = id ? doc.getElementById(id) : null;
    return target !== null && (target.matches("use") || target.querySelector("use") !== null);
  });
}

/** Where a picture from outside would be: a quiet box that says so. */
function blockedPicture(img: Element, label: string): Element {
  const box = img.ownerDocument.createElement("span");
  const alt = img.getAttribute("alt")?.trim();
  box.textContent = alt ? `${label}: ${alt.slice(0, 200)}` : label;
  const px = (name: string) => Math.min(Math.max(Number.parseInt(img.getAttribute(name) ?? "", 10) || 0, 0), 800);
  box.setAttribute(
    "style",
    `display:inline-flex;box-sizing:border-box;align-items:center;justify-content:center;max-width:100%;min-width:${Math.max(px("width"), 120)}px;min-height:${Math.max(px("height"), 56)}px;padding:8px 12px;border:1px dashed #767676;border-radius:6px;background:#f2f2f2;color:#444;font:13px/1.4 system-ui,sans-serif;text-align:center`,
  );
  return box;
}

/**
 * The document to show for a block, or a PreviewError. The text is parsed into a document of its
 * own that is never shown: nothing in it runs or loads, and it is not part of the app's page.
 */
export function preparePreview(source: string, kind: PreviewKind, blockedLabel: string): Preview {
  if (source.length > MAX_PREVIEW_CHARS) throw new PreviewError("tooLarge");
  const doc = new DOMParser().parseFromString(source, "text/html");
  if (tooDeep(doc.documentElement)) throw new PreviewError("tooLarge");
  const hadScript = doc.querySelector("script") !== null;
  let blocked = 0;

  for (const el of doc.querySelectorAll(REMOVED_ELEMENTS)) el.remove();
  if (repeatsRepeats(doc)) throw new PreviewError("tooLarge");
  // These move by themselves, or swallow the rest of the text when it is written out again.
  for (const el of doc.querySelectorAll("marquee, plaintext, xmp, listing")) {
    const plain = doc.createElement("div");
    plain.append(...el.childNodes);
    el.replaceWith(plain);
  }

  for (const el of [doc.documentElement, ...doc.documentElement.querySelectorAll("*")]) {
    const tag = el.localName.toLowerCase();
    const picture = tag === "img" ? (el.getAttribute("src") ?? el.getAttribute("srcset")) : tag === "image" ? (el.getAttribute("href") ?? el.getAttribute("xlink:href")) : tag === "input" ? el.getAttribute("src") : null;
    for (const { name, value } of [...el.attributes]) if (!keepsAttribute(tag, name, value)) el.removeAttribute(name);
    const style = el.getAttribute("style");
    if (style !== null) {
      const own = prepareInlineCss(style);
      blocked += own.blocked;
      el.setAttribute("style", own.css);
    }
    if (tag === "style") {
      const own = prepareCss(el.textContent ?? "");
      blocked += own.blocked;
      el.textContent = own.css;
    }
    if (picture !== null && !["src", "href", "xlink:href"].some((name) => el.hasAttribute(name))) {
      blocked += 1;
      if (tag === "img") el.replaceWith(blockedPicture(el, blockedLabel));
    }
  }

  const words = doc.body.cloneNode(true) as HTMLElement;
  for (const el of words.querySelectorAll("style")) el.remove();
  const text = (words.textContent ?? "").replace(/\s+/g, " ").trim();
  const drawn = text !== "" || doc.body.querySelector("img, svg, input, button, select, textarea, progress, meter, hr, [style], [class], [id]") !== null;
  if (!drawn) throw new PreviewError(hadScript ? "needsScript" : "empty");
  // A page that a script would have built: its frame is there, with nothing in it.
  if (hadScript && text === "" && !doc.body.querySelector("img, svg, input, button, select, textarea")) throw new PreviewError("needsScript");

  doc.head.insertAdjacentHTML("afterbegin", previewHead(kind));
  return { html: `<!doctype html>${doc.documentElement.outerHTML}`, text: text.length > TEXT_CHARS ? `${text.slice(0, TEXT_CHARS)}…` : text, blocked, hadScript };
}
