/** How classified provider failures are explained to the user. */
import type { FailureClass, FailureKind } from "./api";
import { t, localizeFields, localizeTable } from "@/lib/i18n";

export interface FailureCopy {
  title: string;
  /** What the user can do about it. */
  advice: string;
}

const COPY: Record<FailureKind, FailureCopy> = {
  rate_limited: { title: "Rate limited", advice: "The AI service is limiting how often this account can be used right now. Wait and try again, or switch to another account or model." },
  quota_exhausted: { title: "Quota or credit exhausted", advice: "This account has used up its allowance or credit. Top it up on the AI service's website, or switch to another account." },
  auth: { title: "Authentication failed", advice: "The AI service did not accept the saved key. Replace it in AI Accounts." },
  missing_credential: { title: "No API key stored", advice: "This account needs an API key. Add one in AI Accounts." },
  credential_store: { title: "Saved keys cannot be read", advice: "Your saved keys could not be read from the protected Windows password store. Check that you are signed in to Windows normally, then try again." },
  model_not_found: { title: "Model not found", advice: "The AI service does not offer this model on this account. Refresh the model list or pick another model." },
  context_too_long: { title: "Conversation too long for this model", advice: "The thread exceeds this model's context window. Switch to a model with a larger context, or start a new conversation." },
  unsupported: { title: "Not supported by this model", advice: "This model cannot handle the request. Pick a different model." },
  invalid_request: { title: "Request rejected", advice: "The AI service did not accept this request. Trying again without changing anything will not help." },
  server: { title: "Problem at the AI service", advice: "The AI service has a problem on its side. Try again shortly, or switch to another account." },
  network: { title: "Network error", advice: "The AI service could not be reached. Check your internet connection; if the model runs on this computer, check that its program is running." },
  timeout: { title: "Timed out", advice: "The AI service did not answer in time. Try again, or switch to another account or model." },
  decode: { title: "Unexpected response", advice: "The answer from the AI service could not be read. Try again; if it keeps happening, the address may not belong to a compatible service." },
  no_route: { title: "No usable account for this model", advice: "Every account with this model is paused after errors, switched off or over its monthly limit. Wait a little, clear the error in AI Accounts, or pick another model." },
  internal: { title: "Internal error", advice: "Something failed inside AmericanAI. The log file in the data folder has the details." },
};

/** OpenAI refuses the ChatGPT plan itself (`aai_gateway::profiles::chatgpt_plan`): there is no key to replace. */
const PLAN_REFUSED = /subscription_sharing_user_not_eligible|OpenAI does not allow the ChatGPT plan here/;

/** The ChatGPT plan is at a limit: nothing to top up here, and no switching to another account (OpenAI's terms). */
const PLAN_LIMIT = "subscription_sharing_usage_limit_exceeded";

/** `message`: the failure's own text, which tells a ChatGPT plan from an account with a key. */
export function failureCopy(kind: string | null | undefined, message?: string | null): FailureCopy {
  if (kind === "quota_exhausted" && message?.includes(PLAN_LIMIT)) return { title: t("chatgptSignIn.limitTitle"), advice: `${t("chatgptSignIn.limitHint")} ${t("chatgptSignIn.noSwitchAtLimit")}` };
  if (kind === "auth" && message && PLAN_REFUSED.test(message)) return { title: t("chatgptSignIn.refusedTitle"), advice: t("chatgptSignIn.instead") };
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
