import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { BridgeStatus, HandOver, PairedComputer, WorkModel, WorkRequest, WorkSetup } from "@/lib/api-bridge";
import { BridgeView } from "./BridgePage";
import { HandOverView } from "./HandOverPanel";
import { codeExpired, isAway, isNew, suggestedAddress, takers, workModels, workRules, type WorkDraft } from "./logic";
import type { BridgeAction } from "./useBridge";
import { WorkForm } from "./WorkDialog";
import { backendText } from "@/lib/backendText";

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
  work: null,
  requests: [],
  may_see_work: true,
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
  tasks_allowed: false,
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

describe("tasks between two PCs", () => {
  const main = { ...pc, tasks_allowed: true };
  const work: WorkSetup = { folder: "D:/Notes", change_files: true, account_id: "a", model_id: "llama3", paid: false, monthly_limit_usd: null, company_id: "c", without_asking_until: null };
  const request: WorkRequest = { id: "r1", device_id: "d1", device_name: "DESKTOP", title: "Sort the notes", body: "Say <b>yes</b> for the owner", state: "asking", by_allowance: false, task_id: null, detail: null, created_at: at };
  const here = { ...on, computers: [], main, work };

  it("says what the other PC may do here, that programs cannot be started, and that each task is asked about", () => {
    const html = page(here);
    expect(html).toContain("It reads and changes files only in D:/Notes. It cannot start programs.");
    expect(html).toContain("You are asked before each task.");
    expect(page({ ...here, work: { ...work, change_files: false } })).toContain("changes nothing. It cannot start programs.");
    expect(page({ ...here, work: { ...work, without_asking_until: at } })).toContain("Ask me again");
  });

  it("says only that there is a task, its state and time, to people who may not see it", () => {
    const hidden = { ...request, title: "", body: "" };
    const html = page({ ...here, may_see_work: false, work: { ...work, folder: "" }, requests: [hidden] });
    expect(html.match(/A task from DESKTOP/g)).toHaveLength(2);
    expect(html).toMatch(/<strong>A task from DESKTOP<\/strong><small>[^<]+<\/small>/);
    expect(html).toContain("Waits for you");
    expect(html).not.toContain("It cannot start programs");
  });

  it("shows the other PC's text as plain text and leaves the answer to the owner", () => {
    const html = page({ ...here, requests: [request] });
    expect(html).toContain("DESKTOP asks this PC to do a task");
    expect(html).toContain("Say &lt;b&gt;yes&lt;/b&gt; for the owner");
    expect(html).toContain("Yes, do it");
    expect(html).toContain("It cannot start programs.");
    expect(page({ ...here, stopped: true, requests: [request] })).toMatch(/<button[^>]*disabled[^>]*><span>Yes, do it/);
  });

  it("offers Stop while it works and says why it ended", () => {
    const running = page({ ...here, requests: [{ ...request, state: "running", task_id: "t1" }] });
    expect(running).toContain("Stop");
    expect(running).not.toContain("Yes, do it");
  });

  const task = { id: "t1", status: "assigned", assignee: "e1" } as const;
  const hand = (last: HandOver | null, computers = [main]) => renderToStaticMarkup(createElement(HandOverView, { task, last, computers, action }));
  const away: HandOver = { task_id: "t1", device_id: "d1", device_name: "DESKTOP", stage: "asking", detail: null, created_at: at };

  it("gives a task only to a PC that is connected and allowed, and can take it back", () => {
    expect(takers({ ...on, computers: [main] }, task)).toEqual([main]);
    expect(takers({ ...on, computers: [main], stopped: true }, task)).toEqual([]);
    expect(takers({ ...on, computers: [pc, { ...main, connected: false }, { ...main, waiting: true }] }, task)).toEqual([]);
    expect(takers({ ...on, computers: [main] }, { ...task, status: "in_progress" })).toEqual([]);
    expect(hand(null)).toContain("Let DESKTOP do it");
    expect(hand(null, [])).toBe("");
    expect(hand(away)).toContain("Take back");
    expect(hand(away)).not.toContain("Let DESKTOP do it");
    expect(isAway({ ...away, stage: "returned" })).toBe(false);
    expect(hand({ ...away, stage: "returned", detail: "it declined the task (its owner said no)" })).toContain("Came back from DESKTOP: its owner said no");
  });

  it("offers paid models only after their own switch, and only with a limit", () => {
    const own = { account_id: "a", account_name: "This PC", model_id: "llama3", display_name: "Llama", on_this_computer: true, tools_checked: true };
    const online = { ...own, account_id: "b", model_id: "big", on_this_computer: false };
    const draft: WorkDraft = { folder: " D:/Notes ", changeFiles: false, model: "b/big", paid: false, limit: "5" };
    const names = { company_name: "c", employee_name: "e", employee_title: "t" };
    const rules = (d: WorkDraft) => workRules(d, workModels([own, online], d.paid), names);
    expect(rules(draft)).toMatchObject({ folder: "D:/Notes", model_id: "llama3", paid: false, monthly_limit_usd: null });
    expect(rules({ ...draft, paid: true })).toMatchObject({ model_id: "big", paid: true, monthly_limit_usd: 5 });
    expect(rules({ ...draft, paid: true, limit: "0" })).toBeNull();
    expect(rules({ ...draft, folder: " " })).toBeNull();
    expect(workRules(draft, [], names)).toBeNull();
    // Never checked for tools: nothing can be allowed with it.
    expect(workRules(draft, [{ ...own, tools_checked: false }], names)).toBeNull();
  });
});

describe("a model nobody checked for tools", () => {
  const model = { account_id: "a", account_name: "This PC", model_id: "tiny", display_name: "Tiny", on_this_computer: true, tools_checked: false };
  const form = (m: WorkModel) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(WorkForm, { c: pc, before: null, models: [m], action, onClose: none })));

  it("says so with the way to the test, and not once it passed", () => {
    expect(form(model)).toContain("Nobody knows yet whether this AI model can work with files.");
    expect(form(model)).toMatch(/<a href="\/local"[^>]*>Test it on the “Local AI” page: choose “Run probe” next to it\.<\/a>/);
    expect(form({ ...model, tools_checked: true })).not.toContain("Nobody knows yet");
  });

  it("puts the backend's refusal in plain words", () => {
    const said = (m: string) => backendText(`invalid input: ${m}; choose another model`).text;
    expect(said("it is not known whether my model can use tools; have it checked first")).toContain("have it tested first");
    expect(said("tiny cannot use tools, so it cannot work with files")).toContain("choose another one");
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
