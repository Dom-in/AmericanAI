/** The thinking control: shown only for known levels, honest about changes and cost. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ThinkingView } from "@/lib/api-thinking";
import { notesOf, optionsOf, shows } from "./logic";
import { ThinkingForm } from "./ThinkingControl";

const VIEW: ThinkingView = {
  level: null,
  levels: ["low", "medium", "high"],
  default_level: "medium",
  used: null,
  model: "Model A",
  cost: "tokens",
  last_change: null,
};
const html = (view: Partial<ThinkingView>, compact = false) => renderToStaticMarkup(createElement(ThinkingForm, { view: { ...VIEW, ...view }, compact, defaultOpen: true, onChange: () => {} }));

describe("ThinkingForm", () => {
  it("renders nothing when the model is not known to have levels", () => {
    expect(shows({ ...VIEW, levels: [] })).toBe(false);
    expect(html({ levels: [] })).toBe("");
    expect(html({ levels: [] }, true)).toBe("");
  });

  it("offers the model's levels and says what more costs", () => {
    const out = html({});
    expect(out).toContain("Leave it to the model (Medium)");
    expect(out).toContain(">High<");
    expect(out).not.toContain("Maximum");
    expect(out).toContain("cost more");
    expect(html({ cost: "plan" })).toContain("plan");
    expect(html({ cost: "local" })).toContain("no charge");
    expect(html({}, true)).toContain("More thinking costs more");
  });

  it("says when the chosen level is replaced or not used", () => {
    expect(html({ level: "max", used: "high" })).toContain("so it gets &quot;High&quot;");
    expect(optionsOf({ ...VIEW, level: "max" }).at(-1)).toEqual({ level: "max", available: false });
    const gone = html({ level: "high", levels: [] });
    expect(gone).toContain("no setting for this");
    expect(gone).toContain("Remove my choice");
  });

  it("is a closed section whose summary names the choice, or what the model got instead", () => {
    const closed = (view: Partial<ThinkingView>) => renderToStaticMarkup(createElement(ThinkingForm, { view: { ...VIEW, ...view }, onChange: () => {} }));
    expect(closed({})).toContain("Leave it to the model");
    expect(closed({ level: "low", used: "low" })).toContain("Low");
    expect(closed({ level: "max", used: "high" })).toContain("so it gets &quot;High&quot;");
    expect(closed({})).not.toContain("<select");
  });

  it("tells what a fallback model got last time", () => {
    const change = { at: "2026-12-20T10:00:00Z", model_id: "model-b", asked: "high" as const };
    const v = { ...VIEW, level: "high" as const, used: "high" as const };
    expect(notesOf(v)).toEqual([]);
    expect(notesOf({ ...v, last_change: { ...change, used: "low" } })[0]?.key).toBe("lastMapped");
    expect(html({ ...v, last_change: { ...change, used: null } })).toContain("Last time model-b answered without this setting");
  });
});
