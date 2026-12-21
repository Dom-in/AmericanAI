import { describe, expect, it } from "vitest";
import { t } from "@/lib/i18n";
import { emptyHookForm, HOOK_ACTIONS, hookProblems, OWNER_EVENTS, ownerEvents, toHookSpec, webhookUrlOk, type HookForm } from "./hooks";

const form = (over: Partial<HookForm>): HookForm => ({ ...emptyHookForm(), name: "Ping", title: "Done", ...over });

describe("on-event hooks form", () => {
  it("builds the spec the backend takes", () => {
    expect(toHookSpec(form({ company: "c1" }))).toEqual({ name: "Ping", company: "c1", event: "task_done", action: { type: "notify", title: "Done", body: null }, max_runs_per_hour: 6 });
    expect(toHookSpec(form({ action: "start_automation", target: "w1", event: "ci_failed" })).action).toEqual({ type: "start_automation", workflow_id: "w1" });
    expect(toHookSpec(form({ action: "post_webhook", url: " https://x.test/h ", secretRef: "" })).action).toEqual({ type: "post_webhook", url: "https://x.test/h", secret_ref: null });
    expect(toHookSpec(form({})).company).toBeNull();
  });

  it("says what is missing", () => {
    expect(hookProblems(form({}))).toEqual([]);
    expect(hookProblems(form({ name: " " }))).toEqual(["needName"]);
    expect(hookProblems(form({ title: "" }))).toEqual(["needTitle"]);
    expect(hookProblems(form({ action: "start_automation" }))).toEqual(["needTarget"]);
    expect(hookProblems(form({ action: "post_webhook", url: "http://example.test" }))).toEqual(["needUrl"]);
    expect(hookProblems(form({ action: "post_webhook", url: "https://example.test", secretRef: "account.openai" }))).toEqual(["needSecretPrefix"]);
    expect(hookProblems(form({ perHour: 0 }))).toEqual(["needPerHour"]);
    expect(hookProblems(form({ perHour: 61 }))).toEqual(["needPerHour"]);
  });

  it("accepts https, and http only to this computer", () => {
    for (const u of ["https://hooks.example.test/x", "http://127.0.0.1:8080/h", "http://localhost/h", "http://[::1]/h"]) expect(webhookUrlOk(u), u).toBe(true);
    for (const u of ["http://example.test/h", "ftp://x.test", "https://u:p@x.test/", "nope", ""]) expect(webhookUrlOk(u), u).toBe(false);
  });

  it("has a label for every event, action and problem", () => {
    for (const ev of OWNER_EVENTS) expect(t(`automationHooks.event.${ev}`)).not.toBe(`automationHooks.event.${ev}`);
    for (const a of HOOK_ACTIONS) expect(t(`automationHooks.action.${a}`)).not.toBe(`automationHooks.action.${a}`);
    for (const k of ["needName", "needTitle", "needTarget", "needUrl", "needSecretPrefix", "needPerHour"]) expect(t(`automationHooks.${k}`)).not.toBe(`automationHooks.${k}`);
  });
});

describe("events of repositories", () => {
  it("are offered only to someone who works with code", () => {
    expect(ownerEvents(true)).toEqual([...OWNER_EVENTS]);
    expect(ownerEvents(false)).toEqual(["task_done", "budget_warning", "run_needs_attention"]);
  });
});
