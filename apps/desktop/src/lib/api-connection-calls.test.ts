import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { connectionApi, needsPaidConsent } from "./api-connection";

describe("connection test commands", () => {
  beforeEach(() => invoke.mockReset());

  it("send the argument names the Rust commands take", async () => {
    invoke.mockResolvedValue({ method: { method: "models_list" }, label: "l", billing: "unknown", billing_note: "n", sends_chat_request: false });
    await connectionApi.testPlan("a1");
    expect(invoke).toHaveBeenLastCalledWith("connection_test_plan", { accountId: "a1" });

    invoke.mockResolvedValue({ account_id: "a1", method: { method: "minimal_chat" }, label: "l", billing: "billed", billing_note: "n", sent_chat_request: true, latency_ms: 4 });
    const report = await connectionApi.test("a1", { allow_paid_chat: true });
    expect(invoke).toHaveBeenLastCalledWith("test_connection", { accountId: "a1", options: { allow_paid_chat: true } });
    expect(report.billing).toBe("billed");
    await connectionApi.test("a1");
    expect(invoke).toHaveBeenLastCalledWith("test_connection", { accountId: "a1", options: null });
  });

  it("asks before any billed test, and only then", () => {
    expect(needsPaidConsent({ billing: "billed", sends_chat_request: true })).toBe(true);
    expect(needsPaidConsent({ billing: "billed", sends_chat_request: false })).toBe(true);
    expect(needsPaidConsent({ billing: "unknown", sends_chat_request: false })).toBe(false);
    expect(needsPaidConsent({ billing: "not_billed", sends_chat_request: false })).toBe(false);
  });
});
