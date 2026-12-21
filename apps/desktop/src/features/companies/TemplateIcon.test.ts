import { describe, expect, it } from "vitest";
import { Building2, Store } from "lucide-react";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import { TEMPLATE_ICONS, TemplateIcon } from "./TemplateIcon";

describe("TemplateIcon", () => {
  it("knows every icon word the built-in templates use", () => {
    // Mirrors PICKER_ICONS in crates/aai-org/src/templates/tests.rs.
    expect(Object.keys(TEMPLATE_ICONS).sort()).toEqual(["book", "branch", "code", "flask", "gamepad", "graduation", "laptop", "map-pin", "person", "store", "video"]);
    expect(TEMPLATE_ICONS.store).toBe(Store);
  });

  it("falls back to a building for an unknown or missing word, and stays hidden from screen readers", () => {
    const building = renderToStaticMarkup(createElement(Building2, { className: "template-icon", size: 18, "aria-hidden": "true" }));
    expect(renderToStaticMarkup(createElement(TemplateIcon, { icon: "spaceship" }))).toBe(building);
    expect(renderToStaticMarkup(createElement(TemplateIcon, {}))).toBe(building);
    expect(renderToStaticMarkup(createElement(TemplateIcon, { icon: "store" }))).toContain('aria-hidden="true"');
  });
});
