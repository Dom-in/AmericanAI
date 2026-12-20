import { describe, expect, it } from "vitest";
import { allowedAttribute, allowedElement, DiagramError, isDiagramLanguage, MAX_DIAGRAM_CHARS, MAX_DIAGRAM_LINES, prepareDiagram, safeCss, type DiagramProblem } from "./diagramRules";

function problemOf(source: string): DiagramProblem | null {
  try {
    prepareDiagram(source);
    return null;
  } catch (error) {
    if (error instanceof DiagramError) return error.problem;
    throw error;
  }
}

describe("prepareDiagram", () => {
  it("leaves an ordinary diagram as it is", () => {
    const source = 'flowchart LR\n  A["Two words"] --> B((End))\n  %% a comment';
    expect(prepareDiagram(source)).toBe(source);
  });

  it("drops settings written into the diagram, in every form", () => {
    expect(prepareDiagram('%%{init: {"securityLevel":"loose"}}%%\nflowchart LR\nA-->B')).toBe("\nflowchart LR\nA-->B");
    expect(prepareDiagram("%%{\n init: {\n 'theme': 'forest' }\n}%%\nflowchart LR\nA-->B")).not.toContain("init");
    expect(prepareDiagram("---\nconfig:\n  securityLevel: loose\n---\nflowchart LR\nA-->B")).toBe("flowchart LR\nA-->B");
  });

  it("does not let removing one setting assemble another", () => {
    const source = '%%%%{x}%%{init: {"securityLevel":"loose"}}%%\nflowchart LR\nA-->B';
    expect(problemOf(source) === "blocked" || !prepareDiagram(source).includes("securityLevel")).toBe(true);
    expect(problemOf("%%{init: never closed\nflowchart LR")).toBe("blocked");
  });

  it("keeps a title and quotes it, so it cannot add settings", () => {
    expect(prepareDiagram('---\ntitle: My "plan"\nconfig:\n  theme: dark\n---\nflowchart LR')).toBe('---\ntitle: "My \\"plan\\""\n---\nflowchart LR');
  });

  it.each([
    'flowchart LR\n A@{ img: "https://evil.test/x.png" }',
    "flowchart LR\n A@{ 'img' : 'x' }",
    'flowchart LR\n A["<img src=x onerror=alert(1)>"]',
    'flowchart LR\n A["<script>alert(1)</script>"]',
    'flowchart LR\n A["<iframe src=//evil.test>"]',
    "flowchart LR\n classDef a fill:url(https://evil.test/x)",
    "flowchart LR\n style A fill:URL (x)",
    "flowchart LR\n A[@import 'x']",
    "---\ntitle: <img src=x>\n---\nflowchart LR",
  ])("refuses content from outside: %j", (source) => expect(problemOf(source)).toBe("blocked"));

  it("refuses huge input", () => {
    expect(problemOf("a".repeat(MAX_DIAGRAM_CHARS + 1))).toBe("tooLarge");
    expect(problemOf("a\n".repeat(MAX_DIAGRAM_LINES + 1))).toBe("tooLarge");
  });

  it("calls an empty diagram a mistake", () => expect(problemOf(" \n")).toBe("syntax"));
});

describe("the drawn picture", () => {
  it.each(["script", "foreignObject", "a", "image", "iframe", "animate", "set", "animateTransform", "handler", "audio", "link"])("has no <%s>", (name) =>
    expect(allowedElement(name)).toBe(false),
  );

  it("has drawing elements", () => {
    for (const name of ["svg", "g", "path", "text", "tspan", "marker", "linearGradient", "style"]) expect(allowedElement(name)).toBe(true);
  });

  it.each([
    ["onclick", "x()"],
    ["onLoad", "x()"],
    ["href", "javascript:alert(1)"],
    ["xlink:href", "https://evil.test"],
    ["src", "x"],
    ["xml:base", "https://evil.test"],
    ["style", "fill:url(https://evil.test/x)"],
    ["fill", "url( 'data:image/svg+xml,x')"],
    ["style", "fill:u\\72l(https://evil.test)"],
  ])("loses %s=%j", (name, value) => expect(allowedAttribute(name, value)).toBe(false));

  it.each([
    ["marker-end", "url(#arrow)"],
    ["href", "#shape"],
    ["d", "M0 0L1 1"],
    ["style", "fill:#fff;stroke:rgb(1,2,3)"],
  ])("keeps %s=%j", (name, value) => expect(allowedAttribute(name, value)).toBe(true));

  it("refuses style sheets that import or load", () => {
    expect(safeCss(".a{fill:red}.b{marker:url(#m)}")).toBe(true);
    expect(safeCss("@import 'x';")).toBe(false);
    expect(safeCss(".a{background:url(//evil.test)}")).toBe(false);
    expect(safeCss(".a{background:image-set('x' 1x)}")).toBe(false);
  });
});

it("knows which code is a diagram", () => {
  expect(["mermaid", "Mermaid", "mmd"].every(isDiagramLanguage)).toBe(true);
  expect(["ts", "mermaidx", null].some(isDiagramLanguage)).toBe(false);
});
