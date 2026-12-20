/**
 * Draws a Mermaid diagram from a model's reply as a picture.
 *
 * The source is untrusted. It is checked first (`prepareDiagram`), drawn with Mermaid's strict
 * security level and without HTML labels, then copied through an allowlist, and finally shown as an
 * <img>. An SVG inside <img> has no script, no links, no network and no way to reach the page or
 * the Tauri API, so a miss in the earlier layers still cannot do anything.
 *
 * Mermaid is imported here only, on the first diagram that comes on screen.
 */
import type { Mermaid } from "mermaid";
import { allowedAttribute, allowedElement, DiagramError, MAX_DIAGRAM_CHARS, MAX_DIAGRAM_EDGES, MAX_SVG_CHARS, prepareDiagram, RENDER_TIMEOUT_MS, safeCss } from "./diagramRules";

export interface Drawing {
  /** A data: address of the cleaned SVG. */
  src: string;
  width: number;
  height: number;
}

const THEME_TOKENS = {
  background: "--bg-app",
  node: "--bg-raised",
  cluster: "--bg-surface",
  note: "--bg-hover",
  text: "--text",
  muted: "--text-muted",
  line: "--text-faint",
  border: "--border-input",
  accent: "--accent-text",
  ok: "--ok",
  danger: "--danger",
  info: "--info",
  warn: "--warn",
} as const;
type ThemeColours = Record<keyof typeof THEME_TOKENS, string>;

/** The theme's colours as plain hex, which is what Mermaid can calculate with. */
function readColours(): ThemeColours {
  const probe = document.createElement("span");
  probe.hidden = true;
  document.body.append(probe);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  try {
    const entries = Object.entries(THEME_TOKENS).map(([name, token]) => {
      probe.style.color = `var(${token})`;
      if (!ctx) throw new DiagramError("syntax", "No canvas to read the theme colours with");
      ctx.clearRect(0, 0, 1, 1);
      ctx.fillStyle = getComputedStyle(probe).color;
      ctx.fillRect(0, 0, 1, 1);
      const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data;
      return [name, `#${[r, g, b].map((n) => n!.toString(16).padStart(2, "0")).join("")}`];
    });
    return Object.fromEntries(entries) as ThemeColours;
  } finally {
    probe.remove();
  }
}

/** Changes whenever a theme, accent or contrast change could alter a drawing. */
export function themeKey(): string {
  const { theme, accent, contrast } = document.documentElement.dataset;
  return [theme, accent, contrast].join("/");
}

/**
 * Colours for things told apart by colour alone: pie slices, mind map branches, timeline sections,
 * git branches. These theme colours all stand out from the background, so it labels them.
 */
function series(c: ThemeColours): Record<string, string> {
  const colours = [c.accent, c.info, c.ok, c.warn, c.muted, c.danger];
  const vars: Record<string, string> = {};
  for (let i = 0; i < 12; i++) {
    const colour = colours[i % colours.length]!;
    vars[`pie${i + 1}`] = colour;
    vars[`cScale${i}`] = colour;
    vars[`cScaleInv${i}`] = colour;
    vars[`cScaleLabel${i}`] = c.background;
    if (i < 8) {
      vars[`git${i}`] = colour;
      vars[`gitBranchLabel${i}`] = c.background;
    }
  }
  return vars;
}

function configure(mermaid: Mermaid) {
  const c = readColours();
  const font = getComputedStyle(document.documentElement).getPropertyValue("--font-ui").trim();
  const plain = { htmlLabels: false, useMaxWidth: false };
  const size = { useMaxWidth: false };
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: "strict",
    htmlLabels: false,
    suppressErrorRendering: true,
    logLevel: "fatal",
    maxTextSize: MAX_DIAGRAM_CHARS + 500,
    maxEdges: MAX_DIAGRAM_EDGES,
    fontFamily: font,
    theme: "base",
    darkMode: document.documentElement.dataset.theme !== "light",
    flowchart: { ...plain, curve: "basis", padding: 14 },
    class: plain,
    state: size,
    sequence: { ...size, mirrorActors: false, actorFontSize: 14, messageFontSize: 14, noteFontSize: 14, height: 48, bottomMarginAdj: 8 },
    er: size,
    gantt: { ...size, useWidth: 720, fontSize: 12, sectionFontSize: 12 },
    pie: size,
    journey: size,
    timeline: size,
    mindmap: size,
    gitGraph: size,
    // Flat, softly rounded shapes, like the app's own cards.
    themeCSS: `* { filter: none !important; }
      .node rect, .cluster rect, rect.actor { rx: 8px; ry: 8px; }`,
    themeVariables: {
      darkMode: document.documentElement.dataset.theme !== "light",
      fontFamily: font,
      fontSize: "14px",
      background: c.background,
      primaryColor: c.node,
      primaryTextColor: c.text,
      primaryBorderColor: c.border,
      secondaryColor: c.cluster,
      secondaryTextColor: c.text,
      secondaryBorderColor: c.border,
      tertiaryColor: c.cluster,
      tertiaryTextColor: c.text,
      tertiaryBorderColor: c.border,
      lineColor: c.line,
      textColor: c.text,
      titleColor: c.text,
      edgeLabelBackground: c.background,
      clusterBkg: c.cluster,
      clusterBorder: c.border,
      noteBkgColor: c.note,
      noteTextColor: c.text,
      noteBorderColor: c.border,
      errorTextColor: c.danger,
      activeTaskBorderColor: c.accent,
      todayLineColor: c.accent,
      pieStrokeColor: c.background,
      pieOuterStrokeWidth: "0px",
      pieOpacity: "1",
      pieSectionTextColor: c.background,
      pieTitleTextSize: "16px",
      pieSectionTextSize: "14px",
      pieLegendTextSize: "14px",
      gridColor: c.border,
      taskBorderColor: c.border,
      taskTextColor: c.text,
      taskTextOutsideColor: c.text,
      sectionBkgColor: c.cluster,
      altSectionBkgColor: c.background,
      ...series(c),
    },
    // Nothing inside a diagram may change any of this.
    secure: ["secure", "securityLevel", "startOnLoad", "maxTextSize", "maxEdges", "suppressErrorRendering", "htmlLabels", "flowchart", "class", "state", "sequence", "theme", "themeCSS", "themeVariables", "darkMode", "fontFamily", "altFontFamily", "dompurifyConfig", "logLevel"],
  });
}

/** Copies only drawing elements and harmless attributes, and returns the picture. */
function toDrawing(markup: string): Drawing {
  if (markup.length > MAX_SVG_CHARS) throw new DiagramError("tooLarge");
  // A parsed document is inert: no scripts run and nothing loads while it is cleaned.
  const svg = new DOMParser().parseFromString(markup, "text/html").querySelector("svg");
  if (!svg) throw new DiagramError("syntax", "Mermaid returned no drawing");
  for (const el of [svg, ...svg.querySelectorAll("*")]) {
    if (!allowedElement(el.localName)) {
      // A linked shape is part of the picture (and placed by the link), so the link becomes a plain
      // group. Everything else goes with what is inside it.
      if (el.localName === "a") {
        const group = svg.ownerDocument.createElementNS("http://www.w3.org/2000/svg", "g");
        for (const name of ["transform", "class"]) {
          const value = el.getAttribute(name);
          if (value !== null && allowedAttribute(name, value)) group.setAttribute(name, value);
        }
        group.append(...el.childNodes);
        el.replaceWith(group);
      } else el.remove();
      continue;
    }
    for (const attr of [...el.attributes]) if (!allowedAttribute(attr.name, attr.value)) el.removeAttributeNode(attr);
    if (el.localName === "style" && !safeCss(el.textContent ?? "")) throw new DiagramError("blocked");
  }
  // Without HTML labels Mermaid starts a state's name at the left edge of a box it has widened.
  for (const label of svg.querySelectorAll(".statediagram-state > .label")) {
    label.setAttribute("transform", (label.getAttribute("transform") ?? "").replace(/translate\(\s*-?[\d.]+/, "translate(0"));
    label.setAttribute("text-anchor", "middle");
  }
  const box = (svg.getAttribute("viewBox") ?? "").split(/[\s,]+/).map(Number);
  const [width, height] = [Math.ceil(box[2] ?? 0), Math.ceil(box[3] ?? 0)];
  if (!(width > 0 && height > 0 && width < 20_000 && height < 20_000)) throw new DiagramError("syntax", "The drawing has no usable size");
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  svg.style.removeProperty("max-width");
  return { src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(svg))}`, width, height };
}

let count = 0;

async function draw(text: string): Promise<Drawing> {
  const { default: mermaid } = await import("mermaid");
  configure(mermaid);
  // Mermaid measures text in the page, so it gets a place nobody sees, removed whatever happens.
  const stage = document.createElement("div");
  stage.className = "rr-stage";
  stage.inert = true;
  stage.ariaHidden = "true";
  document.body.append(stage);
  let timer = 0;
  try {
    const late = new Promise<never>((_, reject) => {
      timer = window.setTimeout(() => reject(new DiagramError("timeout")), RENDER_TIMEOUT_MS);
    });
    const { svg } = await Promise.race([mermaid.render(`rr-diagram-${++count}`, text, stage), late]);
    return toDrawing(svg);
  } catch (error) {
    throw error instanceof DiagramError ? error : new DiagramError("syntax", error instanceof Error ? error.message : String(error));
  } finally {
    window.clearTimeout(timer);
    stage.remove();
  }
}

/** Recent drawings, so a reply that is scrolled back or re-mounted when it finishes does not redraw. */
const drawn = new Map<string, Drawing>();
const KEPT = 40;
const keyOf = (source: string) => `${themeKey()}\n${source}`;

export function knownDrawing(source: string): Drawing | undefined {
  return drawn.get(keyOf(source));
}

// Mermaid's settings are global, so diagrams are drawn one after another.
let queue: Promise<unknown> = Promise.resolve();

/** Draws `source` in the current theme. Rejects with a DiagramError. */
export function renderDiagram(source: string): Promise<Drawing> {
  const job = queue.then(async () => {
    const key = keyOf(source);
    const known = drawn.get(key);
    if (known) return known;
    const drawing = await draw(prepareDiagram(source));
    drawn.set(key, drawing);
    if (drawn.size > KEPT) drawn.delete(drawn.keys().next().value!);
    return drawing;
  });
  queue = job.catch(() => undefined); // the caller gets the error; the next diagram still draws
  return job;
}
