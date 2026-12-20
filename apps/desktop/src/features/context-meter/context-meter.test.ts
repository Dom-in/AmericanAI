import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { contextMeterApi, type ContextMeterData } from "@/lib/api-context-meter";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";
import { ContextMeterView } from "./ContextMeter";
import { barWidth, shownShares } from "./logic";

const data = (over: Partial<ContextMeterData> = {}): ContextMeterData => ({
  run_id: "r1",
  employee_id: "e1",
  status: "working",
  executing: true,
  measure: {
    shares: [
      { part: "instructions", tokens: 1000 },
      { part: "tools", tokens: 500 },
      { part: "files", tokens: 8000 },
      { part: "tool_output", tokens: 0 },
      { part: "conversation", tokens: 500 },
      { part: "summary", tokens: 0 },
    ],
    total_tokens: 10_000,
    source: "estimate",
  },
  estimated: true,
  model_id: "m",
  window_tokens: 200_000,
  omitted_messages: 0,
  can_free_tokens: 6000,
  compact_requested: false,
  compacted_at: null,
  ...over,
});

const text = (d: ContextMeterData) =>
  renderToStaticMarkup(createElement(ContextMeterView, { data: d, busy: false, onCompact: () => {} }))
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/\s+/g, " ");

describe("context meter commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("send the argument names the Rust commands take", async () => {
    await contextMeterApi.get({ employee: "e1" });
    expect(invoke).toHaveBeenLastCalledWith("context_meter", { target: { employee: "e1" } });
    await contextMeterApi.compact("r1");
    expect(invoke).toHaveBeenLastCalledWith("context_compact", { runId: "r1" });
  });
});

describe("context meter", () => {
  it("lists what is held, largest first, without empty parts", () => {
    const m = data().measure!;
    expect(shownShares(m).map((s) => s.part)).toEqual(["files", "instructions", "tools", "conversation"]);
    expect(barWidth(8000, 10_000)).toBe("80.0%");
    expect(barWidth(0, 0)).toBe("0%");
  });

  it("says the figures are estimates and names the limit only when it is known", () => {
    expect(text(data())).toContain("About 10K of 200K tokens");
    expect(text(data())).toContain("(estimate)");
    const unknown = text(data({ window_tokens: null }));
    expect(unknown).toContain("limit is not known");
    expect(unknown).not.toContain("200K");
  });

  it("offers compacting only when it helps", () => {
    expect(text(data())).toContain("Compact now");
    expect(text(data())).toContain("Frees about 6K tokens");
    expect(text(data({ can_free_tokens: null }))).not.toContain("Compact now");
    expect(text(data({ compact_requested: true }))).not.toContain("Compact now");
    expect(text(data({ status: "completed", executing: false, can_free_tokens: null }))).not.toContain("Nothing to compact");
  });

  it("shows no figures for an employee working through an outside program", () => {
    expect(text(data({ measure: null }))).not.toMatch(/\d/);
  });

  it("has every message in every language", async () => {
    const keys = (code: (typeof LOCALES)[number]["code"]) => [...messagesOf(code).keys()].filter((k) => k.startsWith("contextMeter.")).sort();
    for (const { code } of LOCALES) {
      await loadLocale(code);
      expect(keys(code), code).toEqual(keys("en"));
    }
  });
});
