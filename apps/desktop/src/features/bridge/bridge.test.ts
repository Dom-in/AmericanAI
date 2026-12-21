import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { BridgeStatus, PairedComputer } from "@/lib/api-bridge";
import { BridgeView } from "./BridgePage";
import { codeExpired, isNew, suggestedAddress } from "./logic";
import type { BridgeAction } from "./useBridge";

const at = "2026-12-21T10:00:00Z";
const off: BridgeStatus = {
  on: false,
  stopped: false,
  this_computer: "LAPTOP",
  accepts_computers: false,
  listening: null,
  problem: null,
  addresses: [
    { ip: "172.20.0.1", adapter: "Virtual", main: false },
    { ip: "192.168.1.5", adapter: "Wi-Fi", main: true },
  ],
  code_expires_at: null,
  computers: [],
  main: null,
  main_problem: null,
  own_models: [],
};
const pc: PairedComputer = {
  id: "d1",
  name: "DESKTOP",
  connected: true,
  waiting: false,
  check_number: null,
  paired_at: at,
  last_seen_at: at,
  models_allowed: false,
  reports_allowed: true,
  models: [],
  cpu_percent: 12.4,
  memory_total_bytes: 32e9,
  memory_available_bytes: 16e9,
  address: null,
};
const on: BridgeStatus = { ...off, on: true, accepts_computers: true, listening: "192.168.1.5:47873", computers: [pc] };
const none = () => {};
const action: BridgeAction = { run: none, busy: false, error: null, asksPassphrase: false, retry: none, reset: none };
const page = (status: BridgeStatus, a: BridgeAction = action) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(BridgeView, { status, action: a, onLink: none })));

describe("Bridge Network page", () => {
  it("starts with what it is for and one button", () => {
    const html = page(off);
    expect(html).toContain("Use another PC&#x27;s AI models");
    expect(html.match(/Link a PC/g)).toHaveLength(1);
    expect(html).not.toContain('role="switch"');
    expect(html).toContain("cannot be reached over the internet");
  });

  it("asks to compare the numbers before anything can be allowed", () => {
    const html = page({ ...on, computers: [{ ...pc, waiting: true, check_number: "482 190 339" }] });
    expect(html).toContain("482 190 339");
    expect(html).toContain("Yes, the same");
    expect(html).not.toContain("Use its AI models here");
  });

  it("does not let a pairing be confirmed without the number", () => {
    const html = page({ ...on, computers: [{ ...pc, waiting: true }] });
    expect(html).toMatch(/<button[^>]*disabled[^>]*><span>Yes, the same/);
  });

  it("says why there are no models yet, then which are ready and where texts go", () => {
    expect(page(on)).toContain("Your companies can then choose them");
    expect(page({ ...on, computers: [{ ...pc, models_allowed: true }] })).toContain("switch on “Let LAPTOP use the AI models on this PC”");
    expect(page({ ...on, computers: [{ ...pc, models_allowed: true, connected: false }] })).toContain("when DESKTOP is on");
    const html = page({ ...on, computers: [{ ...pc, models_allowed: true, models: ["llama3", "qwen3"] }] });
    expect(html).toContain("Ready to use: llama3 and qwen3");
    expect(html).toContain("is sent to that PC");
  });

  it("names what would be shared before the owner allows it", () => {
    const main = { ...pc, address: "192.168.1.5:47873" };
    const html = page({ ...on, computers: [], main, own_models: ["llama3"] });
    expect(html).toContain("Let DESKTOP use the AI models on this PC");
    expect(html).toContain("This would share: llama3. Your keys and online AI services are never shared.");
    expect(page({ ...on, computers: [], main })).toContain("Set up local AI");
  });

  it("shows the emergency stop, and does not offer to link during it", () => {
    const html = page({ ...on, stopped: true, listening: null });
    expect(html).toContain("The emergency stop is on, so no PC is connected.");
    expect(html).toMatch(/<button[^>]*disabled[^>]*>(?:(?!<\/button>).)*Link a PC/);
  });

  it("explains each problem and what helps", () => {
    expect(page({ ...on, listening: null, problem: "address_gone" })).toContain("Use 192.168.1.5 (Wi-Fi)");
    expect(page({ ...on, listening: null, problem: "key_missing", computers: [] })).toContain("Start over");
    expect(page({ ...on, main: pc, main_problem: "removed_there" })).toContain("DESKTOP no longer knows this PC");
  });
});

describe("logic", () => {
  it("suggests the address in use, then the home network's, never an unknown one", () => {
    expect(suggestedAddress(off)).toBe("192.168.1.5");
    expect(suggestedAddress({ ...off, listening: "172.20.0.1:47873" })).toBe("172.20.0.1");
    expect(suggestedAddress({ listening: null, addresses: [] })).toBe("");
  });
  it("knows a page nobody used from one that is switched off", () => {
    expect(isNew(off)).toBe(true);
    expect(isNew({ ...off, computers: [pc] })).toBe(false);
  });
  it("knows when a code has run out", () => {
    expect(codeExpired(at, new Date("2026-12-21T09:59:59Z"))).toBe(false);
    expect(codeExpired(at, new Date(at))).toBe(true);
  });
});
