import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import sourceRs from "../../../../../crates/aai-app/src/automations/checks/source.rs?raw";
import type { ModelEntry } from "@/lib/api";
import { CHECK_PROBLEMS, type CheckRunView, type CheckView, type ModelView } from "@/lib/api-automation-checks";
import type { AutomationHealth, AutomationRunView, AutomationView } from "@/lib/api-automations";
import { backendText } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { LOCALES, loadLocale, messagesOf, setLocale } from "@/lib/i18n";
import { AutomationRow } from "./AutomationsPage";
import { RunRow } from "./RunHistory";
import { checkForm, checkLines, modelGroups, modelLine, quietText, sameModel, sameSource, sourceOf } from "./work-options";
import { CheckFields, ModelField } from "./WorkOptions";

afterEach(() => setLocale("en"));

const render = (node: ReactNode, client = new QueryClient()) => renderToStaticMarkup(createElement(QueryClientProvider, { client }, node));
const look = (over: Partial<CheckRunView> = {}): CheckRunView => ({ result: "nothing_new", checked_at: "2026-12-14T09:00:00Z", problem: null, detail: null, ...over });
const failed = look({ result: "failed", problem: "unreachable", detail: "it could not be reached (dns)" });
const check = (over: Partial<CheckView> = {}): CheckView => ({ source: { type: "web", url: "https://example.com/news" }, repository: null, last: look(), not_before: null, ...over });
const model = (over: Partial<ModelView> = {}): ModelView => ({ account_id: "a1", model_id: "m1", account_name: "Work", model_name: "Fast", state: "ready", away_since: null, away_model: null, ...over });
const entry = (account: string, id: string, over: Partial<ModelEntry> = {}) =>
  ({ account_id: account, account_name: `Account ${account}`, account_enabled: true, available: true, overrides: { disabled: false }, info: { model_id: id, display_name: id.toUpperCase() }, ...over }) as unknown as ModelEntry;
const row = (over: Partial<AutomationView>) =>
  ({
    workflow: { id: "w1", name: "News", enabled: true, steps: [] },
    company_name: "Acme",
    trigger: "Every hour",
    availability: { unavailable: [], trigger_note: null, needs_company: false },
    stats: { workflow_id: "w1", total: 1, by_status: {}, average_duration_ms: null, last_run_at: null, last_status: null },
    next_run_at: null,
    ...over,
  }) as unknown as AutomationView;
const run = (status: string, view: CheckRunView | null, error: string | null = null) =>
  ({ workflow_name: "News", check: view, run: { id: "r1", status, trigger: { kind: "schedule", payload: null, event: null, actor: null }, error, created_at: "2026-12-14T09:00:00Z" } }) as unknown as AutomationRunView;

describe("what is watched", () => {
  it("turns the form into a choice, and nothing half filled in", () => {
    const form = checkForm(null);
    expect(sourceOf(form)).toBeNull();
    expect(sourceOf({ ...form, watch: "web" })).toBeUndefined();
    expect(sourceOf({ ...form, watch: "web", url: "example.com" })).toBeUndefined();
    expect(sourceOf({ ...form, watch: "web", url: " https://example.com/a " })).toEqual({ type: "web", url: "https://example.com/a" });
    expect(sourceOf({ ...form, watch: "path", path: "" })).toEqual({ type: "path", path: "." });
    expect(sourceOf({ ...form, watch: "repository" })).toBeUndefined();
    expect(sourceOf({ ...form, watch: "repository", repository: "r1" })).toEqual({ type: "repository", repository_id: "r1" });
  });

  it("reads a saved choice back unchanged", () => {
    for (const source of [null, { type: "web", url: "https://a.example" }, { type: "path", path: "." }, { type: "path", path: "in/a.csv" }, { type: "repository", repository_id: "r1" }] as const) {
      expect(sourceOf(checkForm(source))).toEqual(source);
      expect(sameSource(source, source)).toBe(true);
    }
    expect(sameSource(null, { type: "path", path: "." })).toBe(false);
  });

  it("asks only for what the kind needs, and says that no AI is used to look", () => {
    const fields = (watch: "every" | "web" | "path" | "repository") => render(createElement(CheckFields, { companyId: "c1", value: { ...checkForm(null), watch }, onChange: () => {} }));
    expect(fields("every")).not.toContain("<input");
    expect(fields("web")).toContain('type="url"');
    expect(fields("web")).toContain("without using AI");
    expect(fields("path")).toContain("<datalist");
    expect(fields("repository")).toContain("Choose a repository");
  });
});

describe("the history", () => {
  it("shows a quiet check as checked, with nothing that looks broken", () => {
    const html = render(createElement(RunRow, { view: run("succeeded_silently", look()), onOpen: () => {} }));
    expect(html).toContain("Checked, nothing new");
    expect(html).not.toContain("Nothing to report");
    expect(html).toContain("2026-12-14T09:00:00Z");
    expect(render(createElement(RunRow, { view: run("succeeded_silently", look({ result: "first_look" })), onOpen: () => {} }))).toContain("First look");
    expect(render(createElement(RunRow, { view: run("succeeded_silently", null), onOpen: () => {} }))).toContain("Nothing to report");
  });

  it("shows a failed check as failed, with the reason and never as nothing new", () => {
    const html = render(createElement(RunRow, { view: run("failed", failed, "pre-check failed: it could not be reached (dns)"), onOpen: () => {} }));
    expect(html).toContain("Failed");
    expect(html).toContain("It could not be reached.");
    expect(html).not.toContain("nothing new");
    expect(html).not.toContain("pre-check");
  });

  it("names a quiet run by what its look stored", () => {
    expect(quietText([{ step_id: "@pre_check", output: { found: false, first_look: false } }])).toBe("Checked, nothing new");
    expect(quietText([{ step_id: "@pre_check", output: { found: true } }])).toBeNull();
    expect(quietText([{ step_id: "@pre_check", output: null }])).toBeNull();
    expect(quietText([{ step_id: "work", output: { found: false } }])).toBeNull();
  });
});

describe("the row", () => {
  it("says what is watched and how the last look went", () => {
    expect(checkLines(check({ last: null })).map((l) => l.text)).toEqual(["Works only when this changes: https://example.com/news", "Not checked yet"]);
    expect(checkLines(check())[1]).toMatchObject({ warn: false, text: expect.stringContaining("Checked, nothing new") });
    const bad = checkLines(check({ last: failed, not_before: "2026-12-14T10:00:00Z" }));
    expect(bad[1]).toMatchObject({ warn: true, detail: failed.detail });
    expect(bad[2]!.text).toContain("Tries again after");
    expect(checkLines(check({ source: { type: "path", path: "." } }))[0]!.text).toContain("work folder");
    expect(checkLines(check({ source: { type: "repository", repository_id: "r1" } }))[0]!.text).toContain("no longer connected");
  });

  it("says a failed check once, and shows no check or model for an automation without them", () => {
    const health: AutomationHealth = { workflow_id: "w1", status: "failing", failure_streak: 1, last_success_at: null, last_failure_at: "2026-12-14T09:00:00Z", last_error: "pre-check failed: it could not be reached (dns)" };
    const html = render(createElement(AutomationRow, { view: row({ check: check({ last: failed }), can_check: true }), health, onHistory: () => {} }));
    expect(html.match(/could not be reached\./g)).toHaveLength(1);
    const later = render(createElement(AutomationRow, { view: row({ check: check(), can_check: true }), health, onHistory: () => {} }));
    expect(later).toContain("Last failed");
    expect(later).not.toContain("pre-check");
    const plain = render(createElement(AutomationRow, { view: row({}), onHistory: () => {} }));
    expect(plain).not.toContain("Works only when");
    expect(plain).not.toContain("AI model");
  });

  it("names the model, why it is not used, and what happens meanwhile", () => {
    expect(modelLine(model())).toEqual({ text: "AI model: Fast (Work)", warn: false });
    const gone = model({ state: "account_gone", away_since: "2026-12-14T09:00:00Z" });
    expect(modelLine(gone)).toEqual({ text: "Fast (Work) cannot be used: its account was removed. The work waits.", warn: true });
    expect(modelLine({ ...gone, away_model: "small (Home)" }).text).toContain("For now small (Home) does the work.");
    // Not tried since it stopped working: nothing is claimed about the work.
    expect(modelLine(model({ state: "signed_out" })).text).toBe("Fast (Work) cannot be used: the sign-in or key no longer works.");
  });
});

describe("the model", () => {
  it("offers only models that can be used, by connection", () => {
    const groups = modelGroups([entry("a", "m1"), entry("b", "m2"), entry("a", "m3"), entry("a", "off", { overrides: { disabled: true } as never }), entry("c", "gone", { available: false })]);
    expect(groups.map((g) => [g.name, g.models.map((m) => m.info.model_id)])).toEqual([
      ["Account a", ["m1", "m3"]],
      ["Account b", ["m2"]],
    ]);
  });

  it("starts with the usual model and keeps naming a chosen one that is gone", () => {
    const client = new QueryClient();
    client.setQueryData(queryKeys.models, [entry("a", "m1")]);
    const field = (value: { account_id: string; model_id: string } | null) => render(createElement(ModelField, { value, stored: "Old one", onChange: () => {} }), client);
    expect(field(null)).toContain("usual model");
    expect(field(null)).not.toContain("Old one");
    expect(field({ account_id: "z", model_id: "m9" })).toContain("Old one (not available now)");
    expect(sameModel(null, null)).toBe(true);
    expect(sameModel({ account_id: "a", model_id: "m1" }, null)).toBe(false);
  });
});

describe("sentences from the backend", () => {
  it("recognises every stored reason of a failed check, in the words the backend uses", () => {
    const table = sourceRs.slice(sourceRs.indexOf("const PROBLEMS"), sourceRs.indexOf("impl CheckProblem"));
    const sentences = [...table.matchAll(/CheckProblem::(\w+),\s*"([^"]+)"/g)].map((m) => [m[1]!.replace(/(?<!^)([A-Z])/g, "_$1").toLowerCase(), m[2]!] as const);
    expect(sentences.map((s) => s[0]).sort()).toEqual(CHECK_PROBLEMS.filter((p) => p !== "other").sort());
    for (const [problem, sentence] of sentences) {
      expect(backendText(`invalid input: the first check did not work: ${sentence} (more)`).key).toBe(`autoCheck.${problem}`);
      expect(backendText(`pre-check failed: ${sentence}`).key).toBe(`autoCheck.${problem}`);
    }
  });

  it("explains work that waits for the automation's model", () => {
    const shown = backendText("Waiting for an available model: the model chosen for this automation is not available: Fast (Work): the account is gone.");
    expect(shown.key).toBe("wait.modelBecause");
    expect(shown.text).toContain("chosen for this automation");
  });

  it("has every text in every language", async () => {
    await loadLocale("en");
    const keys = [...messagesOf("en").keys()].filter((k) => k.startsWith("automationCheck.") || k.startsWith("backend.autoCheck."));
    expect(keys.length).toBeGreaterThan(50);
    for (const { code: l } of LOCALES) {
      await loadLocale(l);
      const m = messagesOf(l);
      expect(keys.filter((k) => !m.has(k)), l).toEqual([]);
    }
  });
});
