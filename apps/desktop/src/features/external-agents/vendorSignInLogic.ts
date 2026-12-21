import type { VendorSignInView } from "@/lib/api-vendor-sign-in";
import { formatDate, t } from "@/lib/i18n";

/** What the card is about right now. One of these at a time. */
export type Stage = "running" | "not_installed" | "connected" | "ready";

export function stageOf(v: VendorSignInView): Stage {
  if (v.running) return "running";
  if (!v.installed) return "not_installed";
  // An app that cannot say whether it is signed in counts as connected once the owner added it.
  if (v.in_use && (v.account?.state === "signed_in" || v.account?.state === "unknown")) return "connected";
  return "ready";
}

export const names = (v: VendorSignInView) => ({ vendor: v.vendor, app: v.app, account: v.account_name, name: v.name ?? v.account_name });

/** Which account this is: the app, and for a further account what the owner called it. */
export const accountTitle = (v: VendorSignInView) => (v.name === null ? v.app : `${v.app}: ${v.name}`);

/** Belongs in the list of what is connected: in use, or added there by the owner. */
export const isListed = (v: VendorSignInView) => v.account_of !== null || stageOf(v) === "connected";

/** How the last try ended, when the rest of the card does not already say it. */
export function resultText(v: VendorSignInView): { tone: "warn" | "muted"; text: string } | null {
  const n = names(v);
  if (v.running || stageOf(v) === "connected") return null;
  switch (v.last) {
    case "cancelled":
      return { tone: "muted", text: t("vendorSignIn.cancelled") };
    case "stopped":
      return { tone: "warn", text: t("vendorSignIn.stopped") };
    case "timed_out":
      return { tone: "warn", text: t("vendorSignIn.timedOut") };
    case "offline":
      return { tone: "warn", text: t("vendorSignIn.offline", n) };
    case "not_finished":
      return { tone: "warn", text: t("vendorSignIn.notFinished", n) };
    case "unconfirmed":
      return { tone: "warn", text: t("vendorSignIn.unconfirmed", n) };
    case "failed":
      return { tone: "warn", text: t("vendorSignIn.failed", n) };
    case "signed_in":
    case null:
      return null;
  }
}

/** Who pays, in plain words. Never a plan name or an amount left: the app reports neither. */
export function billingText(v: VendorSignInView): string {
  const n = names(v);
  if (v.account?.state !== "signed_in") return t("vendorSignIn.unconfirmed", n);
  switch (v.account.billing) {
    case "plan":
      return t("vendorSignIn.planNote", n);
    case "api_key":
      return t("vendorSignIn.keyNote", n);
    case "other_provider":
      return t("vendorSignIn.otherNote", n);
    case "not_reported":
      return t("vendorSignIn.accountNote", n);
  }
}

/** The app works with a key or another provider, so the owner's own account is still on offer. */
export const notOnAccount = (v: VendorSignInView) => v.account?.state === "signed_in" && (v.account.billing === "api_key" || v.account.billing === "other_provider");

export function endsText(v: VendorSignInView): string | null {
  if (v.account?.state !== "signed_in" || !v.account.ends_at) return null;
  return t("vendorSignIn.endsAt", { date: formatDate(v.account.ends_at) });
}
