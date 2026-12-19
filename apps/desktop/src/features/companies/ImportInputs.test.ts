/** Static-render tests (vitest runs without a DOM). */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { InputRequest } from "@/lib/api-bundle";
import { ImportInputs } from "./ImportInputs";

const inputs: InputRequest[] = [
  { placeholder: { key: "m1.p1", kind: "local_path", description: "Folder the server reads <b>x</b>", required: true }, used_by: "m1", filled: false },
  { placeholder: { key: "w1.p1", kind: "sensitive_value", description: "Webhook token", required: false }, used_by: "w1", filled: true },
];
const labels = new Map([["m1", "Files"], ["w1", "Nightly report"]]);
const render = (onSave?: (k: string, v: string) => void) => renderToStaticMarkup(createElement(ImportInputs, { inputs, labels, onSave }));

describe("ImportInputs", () => {
  it("shows one field per placeholder with what uses it and whether it is filled", () => {
    const html = render(() => {});
    expect(html).toContain("Values to fill in");
    expect(html).toContain("Used by Files");
    expect(html).toContain("Used by Nightly report");
    expect(html).toContain("Required");
    expect(html).toContain("Filled in");
    // Descriptions come from the file: escaped text, never markup.
    expect(html).toContain("Folder the server reads &lt;b&gt;x&lt;/b&gt;");
    // A value that looked secret is typed into a password field.
    expect(html).toContain('type="password"');
  });

  it("renders nothing when the file left nothing out", () => {
    expect(renderToStaticMarkup(createElement(ImportInputs, { inputs: [], labels }))).toBe("");
  });

  it("disables saving while another change is saving", () => {
    expect(render(undefined).match(/disabled=""/g)?.length).toBe(2);
  });
});
