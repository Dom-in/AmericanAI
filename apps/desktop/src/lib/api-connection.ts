/**
 * Connection test and whether the provider bills it (aai-gateway
 * gateway/connection.rs: `TestBilling`, `ConnectionTestPlan`,
 * `ConnectionTestReport`; catalog.rs: `KeyTest`). Same mirroring rules as `api.ts`.
 *
 * A test is never called free: a cloud call that generates no tokens is
 * "unknown", because providers do not document such calls as free.
 */
import { call, type AccountId } from "./api";
import { t } from "./i18n";

/** `TestBilling`. */
export const TEST_BILLINGS = ["billed", "not_billed", "unknown"] as const;
export type TestBilling = (typeof TEST_BILLINGS)[number];

/** `KeyTest` (serde tag "method"). `endpoint` is only present for "get". */
export interface KeyTest {
  method: "models_list" | "get" | "minimal_chat" | "not_available";
  endpoint?: unknown;
}

/** `ConnectionTestPlan`: what the test will send, before the owner clicks Test. */
export interface ConnectionTestPlan {
  method: KeyTest;
  label: string;
  billing: TestBilling;
  billing_note: string;
  sends_chat_request: boolean;
}

/** `ConnectionTestReport`: what the test sent. */
export interface ConnectionTestReport {
  account_id: AccountId;
  method: KeyTest;
  label: string;
  billing: TestBilling;
  billing_note: string;
  sent_chat_request: boolean;
  latency_ms: number;
}

/**
 * The shape before `TestBilling` existed: only `billed: bool`. Accepted so the
 * screen keeps working against a backend that has not caught up.
 */
export interface LegacyConnectionTestReport {
  account_id: AccountId;
  method?: KeyTest;
  label?: string;
  billed: boolean;
  latency_ms: number;
}

export type ConnectionTestReportWire = ConnectionTestReport | LegacyConnectionTestReport;

const isBilling = (v: unknown): v is TestBilling => typeof v === "string" && (TEST_BILLINGS as readonly string[]).includes(v);

/**
 * Billing of a report in either shape. An old `billed: false` never meant
 * "free" (it was also sent for untested cloud calls), so it reads as unknown.
 */
export function testBillingOf(report: { billing?: unknown; billed?: unknown }): TestBilling {
  if (isBilling(report.billing)) return report.billing;
  return report.billed === true ? "billed" : "unknown";
}

/** A report in the current shape, whichever shape the backend sent. */
export function normalizeTestReport(report: ConnectionTestReportWire): ConnectionTestReport {
  if ("billing" in report && isBilling(report.billing)) return report;
  const billing = testBillingOf(report);
  return {
    account_id: report.account_id,
    method: report.method ?? { method: billing === "billed" ? "minimal_chat" : "models_list" },
    label: report.label ?? "",
    billing,
    billing_note: "",
    sent_chat_request: billing === "billed",
    latency_ms: report.latency_ms,
  };
}

/**
 * Billing of a model-list test (`models_discover`), which sends no chat
 * request: nothing for a server on this computer, unknown for a cloud provider.
 */
export function listingTestBilling(provider: { local: boolean }): TestBilling {
  return provider.local ? "not_billed" : "unknown";
}

/** Billing of the gateway's own connection test, as `ConnectionTestPlan::for_provider` decides it. */
export function plannedTestBilling(provider: { local: boolean; key_test?: KeyTest | null }): TestBilling {
  if (provider.local) return "not_billed";
  return provider.key_test?.method === "minimal_chat" ? "billed" : "unknown";
}

/** The line shown beside a Test button, before the owner clicks it. */
export function testBillingText(billing: TestBilling): string {
  return t(`connectionTest.billing.${billing}`);
}

/** `ConnectionTestOptions`. */
export interface ConnectionTestOptions {
  /** The owner confirmed a billed 1-token chat test. Without it such a test is refused. */
  allow_paid_chat?: boolean;
  /** Model for a chat test; defaults to the account's default model. */
  model?: string | null;
}

/** The test asks the owner first: it sends a chat request the provider bills. */
export function needsPaidConsent(plan: Pick<ConnectionTestPlan, "billing" | "sends_chat_request">): boolean {
  return plan.sends_chat_request || plan.billing === "billed";
}

/** src-tauri commands/accounts.rs. */
export const connectionApi = {
  /** What the test will send and whether it is billed. Sends nothing. */
  testPlan: (accountId: AccountId) => call<ConnectionTestPlan>("connection_test_plan", { accountId }),
  /** Runs the test; a billed chat test only with `allow_paid_chat`. */
  test: async (accountId: AccountId, options?: ConnectionTestOptions) =>
    normalizeTestReport(await call<ConnectionTestReportWire>("test_connection", { accountId, options: options ?? null })),
};
