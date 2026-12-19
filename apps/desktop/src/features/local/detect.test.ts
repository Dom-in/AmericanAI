import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { LocalFinding } from "@/lib/api-local-detect";
import { canAdd, findingsFor, findingText, findingTone, otherFindings, portOf } from "./detect";
import { DetectionCell } from "./LocalPage";

const finding = (over: Partial<LocalFinding>): LocalFinding => ({
  port: 11434,
  base_url: "http://127.0.0.1:11434",
  state: { state: "not_running" },
  models: [],
  loaded: null,
  provider: null,
  existing_account_ids: [],
  ...over,
});

const OLLAMA = { kind: "ollama", default_base_url: "http://localhost:11434" };
const LM = { kind: "lm_studio", default_base_url: "http://localhost:1234/v1" };
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

describe("local detection logic", () => {
  it("reads ports from URLs", () => {
    expect(portOf("http://localhost:1234/v1")).toBe(1234);
    expect(portOf("http://example.test")).toBe(80);
    expect(portOf(null)).toBeNull();
    expect(portOf("not a url")).toBeNull();
  });

  it("puts a finding on the row of its kind, and 'not running' on the row of its port", () => {
    const found = finding({ provider: "ollama", state: { state: "found", runtime: "ollama", tentative: false }, models: ["llama3"] });
    const idle = finding({ port: 1234, base_url: "http://127.0.0.1:1234/v1" });
    expect(findingsFor(OLLAMA, [found, idle])).toEqual([found]);
    expect(findingsFor(LM, [found, idle])).toEqual([idle]);
    expect(findingsFor({ kind: "jan", default_base_url: "http://localhost:1337/v1" }, [found, idle])).toEqual([]);
  });

  it("lists answering servers of no listed kind under other servers", () => {
    const custom = finding({ port: 8080, base_url: "http://127.0.0.1:8080/v1", provider: "custom", state: { state: "open_ai_compatible" }, models: ["m"] });
    expect(otherFindings([OLLAMA, LM], [custom, finding({})])).toEqual([custom]);
  });

  it("offers Add only for usable answers without an account", () => {
    const ok = finding({ provider: "ollama", state: { state: "found", runtime: "ollama", tentative: false } });
    expect(canAdd(ok)).toBe(true);
    expect(canAdd({ ...ok, existing_account_ids: ["a1"] })).toBe(false);
    expect(canAdd(ok, new Set([ok.base_url]))).toBe(false);
    expect(canAdd(finding({ provider: "ollama", state: { state: "needs_key", likely: "ollama" } }))).toBe(false);
    expect(canAdd(finding({}))).toBe(false);
  });

  it("never reads a tentative or unidentified answer as confirmed", () => {
    const tentative = finding({ provider: "jan", state: { state: "found", runtime: "jan", tentative: true }, models: ["a", "b"] });
    expect(findingText(tentative)).toBe("Probably running (not confirmed), 2 models");
    expect(findingTone(tentative)).toBe("warn");
    expect(findingText(finding({ provider: "ollama", state: { state: "found", runtime: "ollama", tentative: false }, models: ["a"] }))).toBe("Answering, 1 model");
    expect(findingText(finding({ provider: "custom", state: { state: "unknown" } }))).toBe("Something answers here, but it could not be identified");
    expect(findingText(finding({}))).toBe("Not running");
    expect(findingTone(finding({}))).toBe("neutral");
  });
});

describe("DetectionCell", () => {
  const render = (props: Parameters<typeof DetectionCell>[0]) => text(renderToStaticMarkup(createElement(MemoryRouter, null, createElement(DetectionCell, props))));

  it("says nothing was checked before the owner presses Detect", () => {
    expect(render({ detection: { status: "idle" }, findings: [] })).toContain("Not probed");
    expect(render({ detection: { status: "running" }, findings: [] })).toContain("Probing");
  });

  it("shows 'Not detected' when the port gave no finding", () => {
    expect(render({ detection: { status: "done", findings: [] }, findings: [] })).toContain("Not detected");
  });

  it("shows the state, address, models and the key hint", () => {
    const f = finding({ provider: "vllm", port: 8000, base_url: "http://127.0.0.1:8000/v1", state: { state: "needs_key", likely: "vllm" } });
    const out = render({ detection: { status: "done", findings: [f] }, findings: [f] });
    expect(out).toContain("Answering, but asks for a key");
    expect(out).toContain("http://127.0.0.1:8000/v1");
    expect(out).toContain("Add it with its key in");
  });
});
