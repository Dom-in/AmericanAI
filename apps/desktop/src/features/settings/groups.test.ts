import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import pageSource from "./SettingsPage.tsx?raw";
import { FOCUS_UPDATES } from "@/features/updates/VersionControl";
import { SETTINGS_GROUPS, groupFrom, groupOf, groupsWith } from "./groups";
import { Section, SettingsIndex } from "./SettingsIndex";

const ids = [...new Set([...pageSource.matchAll(/<Section id="([^"]+)"/g)].map((m) => m[1]!))];
const sections = ids.map((id) => ({ id, label: `label of ${id}` }));
const at = (url: string | { pathname: string; state: unknown }) =>
  renderToStaticMarkup(
    createElement(MemoryRouter, { initialEntries: [url] }, createElement(SettingsIndex, { sections }), ...ids.map((id) => createElement(Section, { key: id, id, children: `body of ${id}` }))),
  );

describe("settings groups", () => {
  it("shows every section of the page under exactly one group", () => {
    expect(ids.length).toBeGreaterThan(8);
    const pages = SETTINGS_GROUPS.map((g) => at(`/settings?tab=${g}`));
    for (const id of ids) expect(pages.filter((html) => html.includes(`body of ${id}`))).toHaveLength(1);
  });

  it("opens the first group for a plain or unknown address", () => {
    expect(groupFrom(null)).toBe("look");
    expect(groupFrom("nonsense")).toBe("look");
    expect(at("/settings")).toContain("body of settings-sec-appearance");
    expect(at("/settings")).not.toContain("body of settings-sec-updates");
  });

  it("opens the group with Updates when the status bar asks for it", () => {
    expect(at({ pathname: "/settings", state: FOCUS_UPDATES })).toContain("body of settings-sec-updates");
  });

  it("keeps a section nobody sorted yet reachable", () => {
    expect(groupOf("settings-sec-new")).toBe("app");
    expect(groupsWith(["settings-sec-new"])).toEqual(["app"]);
  });

  it("marks the open group and names what each one holds", () => {
    const html = at("/settings?tab=safety");
    expect(html.match(/aria-current/g)).toHaveLength(1);
    for (const s of sections) expect(html).toContain(s.label);
  });
});
