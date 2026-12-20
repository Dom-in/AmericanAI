import { describe, expect, it } from "vitest";
import { listingTestBilling, normalizeTestReport, plannedTestBilling, testBillingOf, testBillingText, TEST_BILLINGS } from "./api-connection";

describe("connection test billing", () => {
  it("labels each billing before the test runs, and never calls it free", () => {
    expect(testBillingText("billed")).toBe("This sends a small paid request");
    expect(testBillingText("not_billed")).toBe("No charge (runs on this PC)");
    expect(testBillingText("unknown")).toBe("This AI service may or may not charge for it");
    for (const b of TEST_BILLINGS) expect(testBillingText(b).toLowerCase()).not.toContain("free");
  });

  it("follows the gateway's plan: local is not billed, a chat test is billed, anything else is unknown", () => {
    expect(plannedTestBilling({ local: true, key_test: { method: "minimal_chat" } })).toBe("not_billed");
    expect(plannedTestBilling({ local: false, key_test: { method: "minimal_chat" } })).toBe("billed");
    expect(plannedTestBilling({ local: false, key_test: { method: "models_list" } })).toBe("unknown");
    expect(plannedTestBilling({ local: false })).toBe("unknown");
    expect(listingTestBilling({ local: true })).toBe("not_billed");
    expect(listingTestBilling({ local: false })).toBe("unknown");
  });

  it("accepts the current report and the old billed: bool shape", () => {
    const current = { account_id: "a", method: { method: "minimal_chat" as const }, label: "x", billing: "billed" as const, billing_note: "n", sent_chat_request: true, latency_ms: 5 };
    expect(normalizeTestReport(current)).toBe(current);
    expect(testBillingOf({ billed: true })).toBe("billed");
    // An old "not billed" was also sent for undocumented cloud calls: it is not proof of no charge.
    expect(testBillingOf({ billed: false })).toBe("unknown");
    expect(testBillingOf({ billing: "nonsense" })).toBe("unknown");
    const old = normalizeTestReport({ account_id: "a", billed: true, latency_ms: 9 });
    expect(old).toMatchObject({ billing: "billed", sent_chat_request: true, latency_ms: 9, billing_note: "" });
  });
});
