/** How classified provider failures are explained to the user. */
import type { FailureClass, FailureKind } from "./api";
import { t, localizeFields, localizeTable } from "@/lib/i18n";

export interface FailureCopy {
  title: string;
  /** What the user can do about it. */
  advice: string;
}

const COPY: Record<FailureKind, FailureCopy> = {
  rate_limited: { title: "Rate limited", advice: "The provider is throttling this account. Wait and retry, or switch to another account or model." },
  quota_exhausted: { title: "Quota or credit exhausted", advice: "This account has no remaining quota or credit. Top it up with the provider, or switch to another account." },
  auth: { title: "Authentication failed", advice: "The provider rejected the stored API key. Replace the key in AI Accounts." },
  missing_credential: { title: "No API key stored", advice: "This account needs an API key. Add one in AI Accounts." },
  credential_store: { title: "Credential store unavailable", advice: "The operating system's credential store could not be read. Check that you are signed in to Windows normally, then retry." },
  model_not_found: { title: "Model not found", advice: "The provider does not offer this model on this account. Run discovery again or pick another model." },
  context_too_long: { title: "Conversation too long for this model", advice: "The thread exceeds this model's context window. Switch to a model with a larger context, or start a new conversation." },
  unsupported: { title: "Not supported by this model", advice: "This model cannot handle the request. Pick a different model." },
  invalid_request: { title: "Request rejected", advice: "The provider rejected the request as invalid. Retrying unchanged will not help." },
  server: { title: "Provider error", advice: "The provider had a server-side problem. Retry shortly, or switch to another account." },
  network: { title: "Network error", advice: "The provider could not be reached. Check the connection, or for a local server check that it is running." },
  timeout: { title: "Timed out", advice: "The provider did not answer in time. Retry, or switch to another account or model." },
  decode: { title: "Unexpected response", advice: "The provider's answer could not be understood. Retry; if it persists, the endpoint may not be compatible." },
  no_route: { title: "No usable account for this model", advice: "Every account that offers this model is cooling down, disabled or over its monthly limit. Wait for the cooldown, reset the account's health in AI Accounts, or pick another model." },
  internal: { title: "Internal error", advice: "Something failed inside AmericanAI. The log file in the data folder has the details." },
};

export function failureCopy(kind: string | null | undefined): FailureCopy {
  return (kind && COPY[kind as FailureKind]) || { title: t("lib.failure.fallback.title"), advice: t("lib.failure.fallback.advice") };
}

/**
 * A short reference for an error, safe to quote in a report: the stable error
 * code and, for provider failures, their classification. Never the message.
 */
export function errorReference(code: string | null | undefined, kind?: string | null): string {
  const parts = [code, kind].filter((p): p is string => typeof p === "string" && p !== "");
  return parts.length > 0 ? parts.join("/") : "unclassified";
}

/** What "copy details" puts on the clipboard. */
export function errorReport(reference: string, message: string, at: Date = new Date()): string {
  return `AmericanAI error ${reference}\n${at.toISOString()}\n${message}`;
}

export const FAILURE_CLASS_LABEL: Record<FailureClass, string> = {
  transient: "Temporary",
  account_unavailable: "Account problem",
  model_incompatible: "Model problem",
  fatal: "Request problem",
};
localizeTable(COPY, "lib.failure", ["title", "advice"]);
localizeFields(FAILURE_CLASS_LABEL, "lib.failureClass", ["transient", "account_unavailable", "model_incompatible", "fatal"]);

/** Whether sending the same request again, unchanged, can reasonably succeed. */
export function isRetryable(cls: FailureClass): boolean {
  return cls === "transient";
}
