/** Rendered to static markup (vitest runs without a DOM here). */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AnalysisFilesPanel } from "./AnalysisFiles";
import type { AnalysisGoAhead, PickedFile } from "./api";

const given: AnalysisGoAhead = {
  needed: true,
  switches_on_tools: false,
  authorisation: {
    purpose: "interoperability",
    statement: "Read our own old save files",
    files: ["analysis/t1/save.dat", "analysis/t1/save (2).dat"],
    rights_confirmed: true,
    recorded_by: "u1",
    session_id: "s1",
    recorded_at: new Date().toISOString(),
  },
};
const none: AnalysisGoAhead = { needed: true, switches_on_tools: true, authorisation: null };

function html(state: AnalysisGoAhead, open = true, picked?: PickedFile[]) {
  const nothing = async () => {};
  const panel = createElement(AnalysisFilesPanel, { name: "Rex", state, open, initialPicked: picked, onPick: async () => null, onAllow: nothing, onWithdraw: nothing });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, panel));
}

describe("AnalysisFilesPanel", () => {
  it("asks for files first, and offers no way to allow nothing", () => {
    const h = html(none);
    expect(h).toContain("Rex reads only files you allow here");
    expect(h).toContain("Choose files");
    expect(h).not.toContain("Allow reading these files");
  });

  it("shows what was picked, and what allowing it does, before it is allowed", () => {
    const h = html(none, true, [{ name: "save.dat", bytes: 2048 }]);
    expect(h).toContain("save.dat");
    expect(h).toContain("also switches on the analysis tools for Rex");
    expect(h).toContain("Nothing is copied or read until you press Allow");
    // The right to analyse is never confirmed for the person.
    expect(h).toMatch(/<input type="checkbox"(?![^>]*checked)/);
  });

  it("shows files, purpose and a way to take it back, also once the task is finished", () => {
    for (const open of [true, false]) {
      const h = html(given, open);
      expect(h).toContain("save (2).dat");
      expect(h).toContain("Read our own old save files");
      expect(h).toContain("Withdraw");
      expect(h.includes("Add files")).toBe(open);
    }
  });
});
