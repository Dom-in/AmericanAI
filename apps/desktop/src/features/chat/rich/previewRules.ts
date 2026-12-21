/**
 * What a web page or picture from a reply may keep when it is shown as a preview. Pure:
 * `preparePreview.ts` applies these in the browser.
 *
 * This is the third lock, not the first. The frame has an empty sandbox and a policy without any
 * network (`PREVIEW_POLICY`), and each of those holds without this file. What is removed here would
 * do nothing anyway, or would leave an error page or a gap where the preview should be.
 */

/** Same as the largest block of a reply that is parsed at all. */
export const MAX_PREVIEW_CHARS = 60_000;
export const MAX_PREVIEW_ELEMENTS = 3_000;
export const MAX_PREVIEW_DEPTH = 100;

export type PreviewKind = "html" | "svg";
export type PreviewProblem = "tooLarge" | "empty" | "needsScript";

export class PreviewError extends Error {
  readonly problem: PreviewProblem;
  constructor(problem: PreviewProblem) {
    super(problem);
    this.name = "PreviewError";
    this.problem = problem;
  }
}

/** Whether a fenced block can be previewed, by the language the model gave it. */
export function previewKind(language: string | null): PreviewKind | null {
  if (language === null) return null;
  if (/^x?html?$/i.test(language)) return "html";
  return /^svg$/i.test(language) ? "svg" : null;
}

/** The same for a file, by its name. */
export function previewKindOfFile(name: string): PreviewKind | null {
  return previewKind(/\.([a-z]+)$/i.exec(name)?.[1] ?? null);
}

/** The frame's own policy: nothing from anywhere, except styles and pictures written into the text. */
export const PREVIEW_POLICY = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'";

/** Removed with everything inside: they run, load, embed, or change where the page points. */
export const REMOVED_ELEMENTS =
  "script, iframe, frame, frameset, object, embed, applet, portal, fencedframe, base, link, meta, template, audio, video, source, track, animate, animateTransform, animateMotion, animateColor, set, discard";

const REMOVED_ATTRIBUTES = new Set(
  "srcset imagesrcset data action formaction poster background cite ping manifest codebase classid archive longdesc lowsrc dynsrc profile xml:base srcdoc target download autofocus http-equiv popovertarget popovertargetaction command commandfor interestfor is nonce accesskey contenteditable shadowrootmode".split(" "),
);

const PICTURE = /^data:image\/(?:png|jpe?g|gif|webp|avif|bmp|svg\+xml)[;,]/i;

/**
 * Whether an address is a picture written into the text. One in SVG must not repeat or animate
 * parts of itself: a few nested repeats are enough to keep a computer busy for minutes.
 */
export function isInlinePicture(address: string): boolean {
  const uri = address.trim();
  if (!PICTURE.test(uri)) return false;
  if (!/^data:image\/svg/i.test(uri)) return true;
  const comma = uri.indexOf(",");
  let body = uri.slice(comma + 1);
  try {
    body = /;\s*base64\s*$/i.test(uri.slice(0, comma)) ? atob(decodeURIComponent(body)) : decodeURIComponent(body);
  } catch {
    return false;
  }
  return !/<\s*(?:[\w-]+:)?(?:use|animate\w*|set)\b|<!ENTITY/i.test(body);
}

/** Whether an attribute stays. `tag` in lower case. */
export function keepsAttribute(tag: string, name: string, value: string): boolean {
  const lower = name.toLowerCase();
  if (lower.startsWith("on") || REMOVED_ATTRIBUTES.has(lower)) return false;
  if (lower === "href" || lower === "xlink:href") return (tag !== "a" && tag !== "area" && /^\s*#/.test(value)) || (tag === "image" && isInlinePicture(value));
  if (lower === "src") return tag === "img" && isInlinePicture(value);
  return true;
}

/** Pixels that count as one hundredth of the window's height: a preview has no window of its own. */
const VH = 3.8;

/** A word of a stylesheet that is a height measured against the window, such as `100vh`. */
const WINDOW_HEIGHT = /^(\d+(?:\.\d+)?|\.\d+)[sld]?vh$/i;
/** Longer words are never such a height, and are not worth a closer look. */
const LONGEST_HEIGHT = 24;

const isSpace = (char: string | undefined) => char === " " || char === "\n" || char === "\t" || char === "\r" || char === "\f";

/**
 * Takes every address out of a stylesheet that is not a picture in the text or a part of the page.
 * Read by hand, in one go: every character is looked at a fixed number of times. This runs in the
 * app's own window, where a pattern that tries again from each place could hold up the Stop button.
 */
function takeAddresses(css: string): { css: string; blocked: number } {
  // On the text itself: a lower-case copy can be longer ("İ" becomes two), and its places would be off.
  const opening = /url\(/gi;
  let blocked = 0;
  let out = "";
  let copied = 0;
  let at = 0;
  for (;;) {
    opening.lastIndex = at;
    const start = opening.exec(css)?.index;
    if (start === undefined) break;
    at = start + 4;
    while (isSpace(css[at])) at += 1;
    const quote = css[at] === '"' || css[at] === "'" ? css[at]! : "";
    const from = at + quote.length;
    let to = from;
    if (quote) {
      to = css.indexOf(quote, from);
      if (to < 0) to = css.length;
    } else {
      while (to < css.length && css[to] !== ")" && css[to] !== '"' && css[to] !== "'" && !isSpace(css[to])) to += 1;
    }
    // From here on whatever happens: what was read once is not read again.
    at = Math.min(to + quote.length, css.length);
    while (isSpace(css[at])) at += 1;
    // Not a whole address. The browser ignores it, and the frame's policy holds either way.
    if (css[at] !== ")") continue;
    at += 1;
    const address = css.slice(from, to);
    if (address.startsWith("#") || isInlinePicture(address)) continue;
    if (address && !/^data:/i.test(address)) blocked += 1;
    out += `${css.slice(copied, start)}none`;
    copied = at;
  }
  return { css: out + css.slice(copied), blocked };
}

/**
 * Styles as the preview uses them. Heights measured against the window become fixed, so a page
 * that wants to fill the screen gets a sensible height. Says how many outside pictures it asked for.
 */
export function prepareCss(css: string): { css: string; blocked: number } {
  const own = takeAddresses(css);
  const fixed = own.css.replace(/[\w.#-]+/g, (word) => {
    const height = word.length <= LONGEST_HEIGHT ? WINDOW_HEIGHT.exec(word) : null;
    return height ? `${Math.round(Number(height[1]) * VH * 100) / 100}px` : word;
  });
  return { css: fixed, blocked: own.blocked };
}

/** Styles on one element: they would win over the rule that holds animations still. */
export function prepareInlineCss(css: string): { css: string; blocked: number } {
  return prepareCss(/animation|transition/i.test(css) ? css.replace(/!\s*important/gi, "") : css);
}

/**
 * Our rules, in a layer: plain ones lose to anything the page says, `!important` ones win. An
 * animation goes straight to its end, so what fades in is there and nothing keeps moving.
 */
const RULES = `@layer aai-preview{
:root{color-scheme:light}
body{margin:12px;background:#fff;color:#1a1a1a;font:15px/1.5 system-ui,"Segoe UI",sans-serif}
img,svg{max-width:100%}
img{height:auto}
*,::before,::after{animation-duration:1ms!important;animation-delay:0s!important;animation-iteration-count:1!important;animation-fill-mode:both!important;transition:none!important}
}`;
const SVG_RULES = "@layer aai-preview{body>svg{display:block;margin:0 auto;height:auto;max-height:640px}}";

/** What goes first in the frame's head. The policy is before everything it has to hold for. */
export function previewHead(kind: PreviewKind): string {
  return (
    `<meta http-equiv="Content-Security-Policy" content="${PREVIEW_POLICY}">` +
    '<meta charset="utf-8"><meta name="referrer" content="no-referrer"><meta name="responsive-embedded-sizing" content="allow-origins=*">' +
    `<style>${RULES}${kind === "svg" ? SVG_RULES : ""}</style>`
  );
}
