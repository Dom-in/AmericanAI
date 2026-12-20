/** What a diagram from a reply may contain. Pure: `renderDiagram.ts` applies these in the browser. */

/** Layout runs on the window's own thread and cannot be interrupted, so the input is kept small. */
export const MAX_DIAGRAM_CHARS = 8_000;
export const MAX_DIAGRAM_LINES = 250;
export const MAX_DIAGRAM_EDGES = 200;
/** The drawn result is refused above this size. */
export const MAX_SVG_CHARS = 2_000_000;
export const RENDER_TIMEOUT_MS = 8_000;

export type DiagramProblem = "tooLarge" | "blocked" | "syntax" | "timeout";

export class DiagramError extends Error {
  readonly problem: DiagramProblem;
  constructor(problem: DiagramProblem, detail?: string) {
    super(detail ?? problem);
    this.name = "DiagramError";
    this.problem = problem;
  }
}

/** Asks for something from outside, or for HTML or styling of its own. Such a diagram is shown as code. */
const OUTSIDE = [/\bimg["']?\s*:/i, /<\s*\/?\s*(?:img|image|script|iframe|object|embed|link|style|svg|video|audio|foreignObject|base|meta)\b/i, /\burl\s*\(/i, /@import\b/i, /\bthemeCSS\b/i];

/**
 * The source to draw, or a DiagramError. Settings written into a diagram (a front matter block or
 * `%%{init: …}%%`) are dropped: they could change how the app draws. A front matter title is kept.
 */
export function prepareDiagram(source: string): string {
  if (source.length > MAX_DIAGRAM_CHARS || source.split("\n").length > MAX_DIAGRAM_LINES) throw new DiagramError("tooLarge");
  let text = source.replace(/\r\n?/g, "\n");
  let title: string | undefined;
  const front = /^\s*---[ \t]*\n([\s\S]*?)\n[ \t]*---[ \t]*(?:\n|$)/.exec(text);
  if (front) {
    title = /^title:[ \t]*(.+)$/m.exec(front[1]!)?.[1]?.trim().replace(/^(["'])(.*)\1$/, "$2");
    text = text.slice(front[0].length);
  }
  // Repeated until nothing changes, so removing one directive cannot assemble another.
  for (let before = ""; before !== text; ) {
    before = text;
    text = text.replace(/%%\s*\{[\s\S]*?\}\s*%%/g, "");
  }
  if (/%%\s*\{/.test(text)) throw new DiagramError("blocked");
  if (OUTSIDE.some((rule) => rule.test(text) || (title !== undefined && rule.test(title)))) throw new DiagramError("blocked");
  if (text.trim() === "") throw new DiagramError("syntax");
  return title ? `---\ntitle: ${JSON.stringify(title)}\n---\n${text}` : text;
}

/** Drawing elements only: no script, links, images, embedded HTML or animation. */
const ELEMENTS = new Set(
  "svg g defs symbol use path rect circle ellipse line polyline polygon text tspan title desc style marker lineargradient radialgradient stop clippath mask pattern filter fedropshadow fegaussianblur feoffset feblend feflood fecomposite femerge femergenode fecolormatrix".split(" "),
);

export function allowedElement(name: string): boolean {
  return ELEMENTS.has(name.toLowerCase());
}

/** `url(#id)` points inside the drawing; any other url(), an import or an escape sequence could hide an address. */
export function safeCss(css: string): boolean {
  return !css.includes("\\") && !/@import\b|\bimage-set\s*\(|\bexpression\s*\(|\bsrc\s*\(/i.test(css) && !/url\s*\(\s*(?!["']?#)/i.test(css);
}

export function allowedAttribute(name: string, value: string): boolean {
  const lower = name.toLowerCase();
  if (lower.startsWith("on")) return false;
  if (lower === "href" || lower === "xlink:href") return /^#[\w-]+$/.test(value);
  if (lower === "src" || lower === "srcset" || lower === "xml:base" || lower === "target" || lower === "ping") return false;
  return safeCss(value);
}

/** Whether a fenced block is a diagram. */
export function isDiagramLanguage(language: string | null): boolean {
  return language !== null && /^(?:mermaid|mmd)$/i.test(language);
}
